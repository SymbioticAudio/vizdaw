# Built-in Plug-in Suite — Design

Date: 2026-12-16. Branch `plugin-suite`, cut from `origin/next` at `f04dbdf2`, later rebased onto `next` after
`midi-regions` merges. Release: **27.2.0**.

Inputs:

- The proposal (`sdd-archive/plugin-suite-2026-12-16/PROPOSAL.md`).
- The owner's answers of 2026-12-16, which are binding:
  - built-in only for now;
  - keep Windows in sync with a built-in Channel EQ that becomes the default EQ everywhere;
  - the whole first set ships in 27.2.
- The code at `f04dbdf2`. Every claim about VizDAW below was checked against it. Where the proposal and the code
  differ, the code wins, and §17 lists the differences.

## 1. Intent and why

VizDAW ships two built-ins today:

- **Multi-Q:** a bundled C++ CLAP. It has its own editor, it is under the AGPL, and it is special-cased by ID in
  three crates.
- **The Built-in Synth.**

Windows has **no EQ at all**, because `scripts/build-multiq.sh` does not run there. A MIDI-first song needs
space and glue: reverb, delay, compression and a master limiter. A composer without third-party plug-ins has none
of these. The Co-Producer's bus recipes then fall back to "multi-q only" (`NO_FITTING` in
`crates/vizdaw-mcp/src/recipes.rs`).

This slice adds nine **native Rust effects** inside VizDAW. They are identical on macOS, Linux and Windows. Each is
hosted through the same `PluginInstance` / `AudioProcessor` seam every plug-in uses, so the following work
unchanged:

- the shelf, PDC, bypass and fault detection;
- automation, Learn and gestures;
- bounces and the Co-Producer.

## 2. Goals

1. These nine units ship in 27.2.0 on all three systems:
   - Channel EQ
   - Reverb
   - Delay (tempo-synced)
   - Utility
   - Limiter
   - Compressor (with key input)
   - Modulation (chorus, flanger, phaser)
   - Gate (with key input)
   - Saturator
2. **Channel EQ is the default EQ for new channels everywhere.** Multi-Q stays as an extra on macOS and Linux.
3. Songs save built-in slots in song format **v17**, which is a no-op migration from v16.
4. Every unit:
   - opens in the existing plug-in window, with the generic parameter list;
   - has factory presets;
   - is fully automatable where that is safe;
   - is reachable from the Co-Producer, including a new `mixer.load_preset`;
   - has a user-manual page.
5. The DSP lives in a **host-neutral crate** (`core-dsp`):
   - no `core-*` dependency;
   - no host types;
   - its own parameter tables;
   - planar `f32` buffers.

   A CLAP export stays a small later option.
6. Real-time safety is proven by tests:
   - no allocation;
   - no locks;
   - no non-finite output;
   - no denormals;
   - output that does not depend on the block size.

## 3. Non-goals (to the backlog)

- **Bundled CLAPs or any export** for other apps. The owner said built-in only.
- **User presets** ("Save Preset…"), for any format. 27.2 ships factory presets only (owner question Q2).
- **Custom GPUI panels.** No EQ curve, gain-reduction meter or transfer curve in 27.2 (owner question Q3).
  Gain reduction is shown as a read-only parameter row.
- **DAWproject mapping** of built-ins:
  - the schema's `Equalizer`, `Compressor`, `NoiseGate` and `Limiter` elements;
  - `BuiltinDevice` round trips;
  - switching the DAWproject `Equalizer` import from Multi-Q to Channel EQ.

  On export, built-in slots are left out with a report line.
- Compressor lookahead, a de-esser, a tuner, a loudness meter, instruments (drum or subtractive synth, sampler)
  and the looper.
- Hosting the presets and value-to-text of CLAP and VST3 plug-ins.
- A Plugin Manager row or an on/off switch for built-ins. They are always present.
- Converting a Multi-Q's settings into a Channel EQ.

## 4. Anti-goals (failures even if they technically work)

- **Opening a song with a built-in changes its sound.** Any difference between live playback and bounce, between
  block sizes, or after save and reopen is a bug. The tests pin output that is bit-identical across block sizes.
- **A built-in drops the audio thread into allocation, a lock, a denormal storm or NaN.** One bad unit must not
  take out the mix:
  - the engine's fault bypass is a last resort, not the plan;
  - units sanitise their own input and state.
- **A song made on macOS with Multi-Q is silently rewritten on Windows.** The slot stays Multi-Q as a pass-through
  placeholder, and its settings survive a save there.
- **A banned name in the UI, commands, presets, source headers or docs.** This includes the upstream project's
  name, which may appear only in the licence-text folder and the generated `THIRD-PARTY.txt`.
- **A parameter that is unusable on a linear slider.** For example, 20–20 000 Hz on a straight 0–1 line. Log tapers
  are part of the plumbing, not a later polish.

## 5. Constraints

- **Song format v17**, migrating from v16 (`midi-regions`, merged first). This branch is rebased onto `next` before
  the model task. Older builds refuse a v17 file with their `NewerFormat` message.
- **Third-party names:** no vendor, DAW or brand names (`crates/core-control/tests/names.rs`).
  - The reference DAW is "the reference Rust DAW", and its companion library is "its sister DSP library".
  - Third-party plug-ins are "plug-in A/B/C/D".
- **Owner rules:**
  - every action is a registered command, bindable in Settings › Keys, with nothing menu-only;
  - every new feature gets Co-Producer commands;
  - every command gets a manual page.
- **Licence notices** go through `scripts/third-party-notices.sh` and VizDAW › Licences….
- **Ported code** is taken under **MIT**.
  - It is never copied from AGPL code: Multi-Q is never read.
- **Builds** for this slice run on the Linux test box (24 threads, target directory on `/mnt/hdd3tb`), one crate at a
  time (`cargo test -p`). Checks that need macOS or Windows are marked; CI covers them.
- **The graph:** stereo `f32` (Plan Ruling 9), largest block `MAX_FRAMES = 4096`, rates 44.1–192 kHz
  (`AudioFormat::RATES`), tempo 5–999 bpm (`Bpm::MIN..=Bpm::MAX`).
- **CI:** stops at `cargo fmt --check`.
- **The demo fixture** (`fixtures/demo.vizdaw`) must be regenerated for v17 with
  `cargo run -p vizdaw-play -- --write-demo`.

## 6. Approaches

| | A. Native units through a `Builtin` plug-in format | B. Bundled CLAPs built in the workspace | C. A, with the DSP kept host-neutral |
|---|---|---|---|
| Platforms | Identical everywhere on day one | A bundle per system, signing, glibc checks | As A |
| UI | Generic list now; GPUI panels later (themes, Learn, accessibility tree) | Editor embedding per window system, or generic only | As A |
| Song format | New format value: v17 | None (`clap:` references) | As A |
| Scan and catalog | None: synthetic rows | Scanned, disable-able, "missing" placeholders | As A |
| Use in other apps | No | Yes | Later, with a thin CLAP adapter |

**Chosen: C, with only the A half built now.** It is what the owner asked for (built-in only, DSP host-neutral
anyway). B's costs buy only "use in other apps", which the owner deferred.

## 7. The `Builtin` format in the model and in the file

### Model

- `core_model::mixer::PluginFormat` gains `Builtin`, serialised as `"builtin"`.
- A built-in slot's `PluginRef`:
  - `format: Builtin`;
  - `id`: the unit ID, one of the stable list below;
  - `name`: the unit's name;
  - `vendor: "VizDAW"`;
  - `version`: the unit's state version as text (`"1"`).
- Loading matches on `format` + `id`, as for every format.

**Unit IDs are fixed forever.** Each is listed here as `id` (Name):

- `channel-eq` (Channel EQ)
- `compressor` (Compressor)
- `delay` (Delay)
- `gate` (Gate)
- `limiter` (Limiter)
- `modulation` (Modulation)
- `reverb` (Reverb)
- `saturator` (Saturator)
- `utility` (Utility)

The model does **not** validate unit IDs.

- An unknown ID, for example a unit added after this build, loads as a placeholder: "‹name› is not in this
  version of VizDAW." Audio passes, and its state and overlay are kept and saved back.
- So adding a unit later needs no format bump.
- Parameter IDs in an overlay that the unit does not know are ignored, as for every format.

### The file

- **Migration:** `migrate_v16_to_v17` is the identity, and `VERSION = 17`.
- A built-in slot is written like any slot:
  - `plugin {format:"builtin", id, name, vendor, version}`;
  - `bypass`, `sidechain`;
  - `state`: a blob in `States/`;
  - `params`: the overlay, as `[[id, plain], …]`.
- **The state blob** is UTF-8 JSON:

  ```json
  {"unit":"reverb","version":1,"params":[[1,0],[2,30.0], …]}
  ```

  - Every non-read-only parameter is listed, in ID order.
  - Loading:
    - ignores IDs it does not know;
    - gives a missing ID its default;
    - clamps out-of-range values;
    - turns NaN into the default and clamps ±∞.
  - A blob whose `unit` differs is refused with `StateRejected`, and the slot becomes a placeholder.
- **The catalogue file is unchanged.** Built-ins are never written to it, so its `deny_unknown_fields` reader in
  older builds is unaffected.

## 8. The DSP crate and the host adapter

### `crates/core-dsp`: host-neutral

- **Licence and lints:**
  - `GPL-3.0-only`, with ported files carrying the MIT notice header (§14);
  - **no dependencies**;
  - `#![forbid(unsafe_code)]`;
  - outside tests, it denies `clippy::unwrap_used`, `expect_used`, `indexing_slicing` and `panic`.
- **Debug builds:** `[profile.dev.package.core-dsp] opt-level = 3` in the workspace manifest, so a debug app runs
  nine units in real time.

**Its public API** (names are fixed; the plan gives signatures):

- **`ParamSpec`** is one parameter. Its fields:
  - `id: u32`;
  - `name`;
  - `module`: its group;
  - `min`, `max`, `default`;
  - `taper: Taper` (`Linear | Log`);
  - `unit: Unit` (`None | Db | Hz | Ms | Seconds | Percent | Ratio`);
  - `choices: &'static [&'static str]`;
  - `automatable`;
  - `read_only`;
  - `affects_latency`.

  A parameter with `choices` is stepped, with values `0..choices.len()-1`.
- **`Preset`:** `{ name, values: &'static [(u32, f64)] }`. A parameter it does not list takes its default.
- **`UnitDescriptor`:** `{ id, name, category, params, presets, key_input: bool, state_version: u32, max_gain_db: f32 }`.
  `max_gain_db` (amended during build) is the largest static gain the unit can apply at any setting, with stacking
  boosts added up; the property fuzz uses it (§18).
- **`Transport`:** `{ playing, beats, tempo_bpm }`, copied from `BlockInfo`.
- **`trait Effect: Send`** (the enum `Unit` above is the display unit), with these methods:
  - `descriptor()`;
  - `prepare(sample_rate, max_frames)`: control thread, may allocate;
  - `reset()`: RT;
  - `set_param(index, plain)`: RT;
  - `process(left, right, key: Option<(&[f32], &[f32])>, &Transport)`: RT, in place;
  - `latency() -> u32`;
  - `gain_reduction_db() -> f32`.
- **`registry() -> &'static [&'static UnitDescriptor]`** and **`make(id) -> Option<Box<dyn Effect>>`.**

Units take any sub-block length from 1 to `max_frames`.

### The host adapter: `crates/core-host/src/builtin/`

- **`BuiltinFormat`** is added in `PluginHost::new` beside CLAP and VST3. That one place covers the live host, the
  bounce host (`core-ffi/src/plugins.rs`) and `vizdaw-play`.
  - `prepare` is a no-op job.
  - `finish` makes a `BuiltinInstance` from `core_dsp::make`, or fails with the "not in this version" message.
- **`BuiltinInstance`** implements `PluginInstance`:
  - `info()`:
    - built from the descriptor: kind `Effect`;
    - a stereo main input and output;
    - a stereo `Sidechain` input when `key_input`;
    - latency from `Effect::latency()` after `prepare`.
  - `save_state` / `load_state`: §7.
  - `set_params`: while inactive.
  - `param_value`: from the shared mirror.
  - `editor() = None`.
  - `presets()` / `load_preset()`: §10.
  - `set_offline` → `NoOfflineMode`. Live and bounce render the same.
  - `idle()`: reports `restart` and `latency_changed` when the mirror's wanted latency differs from
    `info().latency`.
- **`BuiltinProcessor`** implements `AudioProcessor` and owns the `Box<dyn Effect>`. For each block:
  1. It applies a pending preset, if any.
  2. It walks `ctx.params_in`, which is already sorted by frame. At each change frame it ends the sub-block, calls
     `set_param`, and continues. That makes automation sample-accurate.
  3. It passes the key only when `ctx.sidechain_routed`.
  4. It writes the applied plain values and the gain reduction to the mirror.
- **The shared mirror** is an `Arc` made in `activate`. It is lock-free:
  - `values: Box<[AtomicU64]>`: f64 bits per parameter;
  - `gain_reduction: AtomicU32`: f32 bits;
  - `wanted_latency: AtomicU32`;
  - `pending_preset: AtomicUsize` (`usize::MAX`: none).
- **`ProcessCtx` gains `sidechain_routed: bool`.** `adapt.rs` sets it from `sidechain.is_some()`. Every other
  `ProcessCtx` literal sets it to `false`. There are ten sites: one in `adapt.rs`, one in `vizdaw-scan`, the rest in
  tests. One of them, `platform-macos/tests/au.rs`, compiles only on macOS (CI).

## 9. Real-time safety rules

1. **Nothing reachable from `process`, `set_param`, `reset` or `gain_reduction_db` allocates, frees, locks, blocks,
   logs or does I/O.**
   - Every buffer is sized in `prepare`. For example, the delay lines are sized for their maximum time at the
     current rate.
   - The sister library's `VecDeque` (limiter min-queue) becomes a fixed-capacity ring.
2. **`core-dsp` uses no `Mutex`, `RwLock`, `Condvar` or channel.** A source-scan test pins this. The adapter's
   mirror is atomics only.
3. **Input sanitising.** A non-finite input or key sample becomes `0.0` before any processing.
4. **State hygiene.** Every recursive state is flushed once per sample: filters, feedback paths, envelopes and LFO
   accumulators. Flushing sets a value to `0.0` when it is non-finite or when `|x| < 1e-15`.
   - VizDAW sets no FTZ/DAZ mode, and `core-dsp` cannot (`forbid(unsafe_code)`), so the units do this themselves.
   - Biquad coefficients and states are `f64`.
5. **Hostile parameters.** NaN takes the default, ±∞ clamps, and out-of-range values clamp. A choice index rounds
   and clamps.
6. **Block-size invariance.**
   - Every control-rate computation is clocked by a sample counter running since `reset`, never by block or
     sub-block starts. Coefficient updates during a ramp happen every **16 frames**.
   - So any split of the same input and the same parameter events gives **bit-identical** output.
7. **Tests:**
   - `core-dsp/tests/rt_alloc.rs`: `core_engine::rt_check::CountingAlloc` as a dev-dependency only, over every
     unit;
   - `core-host/tests/rt_alloc_builtins.rs`: every unit in a real graph, with automation, a sidechain and a preset
     load.

## 10. Parameters, automation, presets and state

### Tapers and units

- `core_host::info::ParamInfo` gains three fields: `taper: ParamTaper`, `unit: ParamUnit` and
  `choices: Vec<String>`.
  - All three are `#[serde(default, skip_serializing_if = …)]`.
  - CLAP and VST3 entries keep the defaults (`Linear`, `None`, empty), so catalogue JSON is byte-identical.
- The types and the maths live in `core_model::automation`:
  - `ParamTaper`, `ParamUnit`;
  - `ParamScale { min, max, stepped, taper }` with `plain(normalised)` and `normalised(plain)`;
  - `param_text(plain, unit, choices, stepped)`.
- **Log taper:**
  - `plain = min·(max/min)^n`;
  - `n = ln(plain/min)/ln(max/min)`;
  - a range with `min <= 0` falls back to linear.
- **Every place that maps automation's 0–1 to a plain value, or back, goes through `ParamScale`:**
  - `adapt.rs` `Core::automate`;
  - the five `param_plain` calls in `core-ffi/src/session.rs`;
  - `creative.rs`;
  - `core-ffi/src/automation.rs`;
  - `vizdaw-app/src/plugin_window.rs` (`normalised`);
  - `vizdaw-gpui/src/plugin_windows/view.rs`;
  - `vizdaw-app/src/strip_chart/lane.rs`.

  With a linear taper the results are bit-identical to today's.
- **`param_text`**, exact:
  - **choices:** `choices[clamp(round(plain))]`;
  - **Db:** `"{:.1} dB"`;
  - **Hz:** below 1000, `"{:.0} Hz"`; from 1000 to 9999.99, `"{:.2} kHz"`; else `"{:.1} kHz"`;
  - **Ms:** below 10, `"{:.2} ms"`; below 100, `"{:.1} ms"`; else `"{:.0} ms"`;
  - **Seconds:** `"{:.2} s"`;
  - **Percent:** `"{:.0}%"`;
  - **Ratio:** `"{:.1}:1"`;
  - **None:** stepped, the integer; else `"{:.2}"`, which is today's text.

  The sign is ASCII `-`, as today.

### Automation

- Every continuous parameter is automatable except those marked otherwise in §11.
- Choices are stepped: they hold, they do not ramp, and they change at the event's frame.
- `affects_latency` parameters are never automatable. Only the Saturator's Oversampling is one.
- **Smoothing inside the units:**
  - gains, mix, width and balance: a 20 ms linear ramp to the target, landing exactly on it;
  - filter frequencies, gains and Q: ramp at the same rate, with coefficients recomputed every 16 frames;
  - delay time (amended during build): a glide whose read speed stays within 0.5× to 1.5× (never backwards), so a
    change of up to 0.25 s takes at most 500 ms; a bigger change crossfades over 30 ms;
  - a choice that changes the structure (Reverb Model, Modulation Mode): 10 ms fade-out, switch, 10 ms fade-in.

### Presets

- 4–7 factory presets per unit, in §11. They are static tables in `core-dsp`. Their names are generic and pass
  `names.rs`.
- **`mixer.load_preset {slot, preset}`** (new; registry class Change; key-only, like `mixer.set_param`):
  - For a built-in slot it builds **one** `MixerCmd::SetPluginParams` step with every non-read-only value from the
    preset (missing ones take their defaults). The undo label is "Load Preset".
  - Any other slot is refused: "Presets of that plug-in are not available here."
  - It needs no running instance, so the Co-Producer preview equals the apply.
- **The plug-in window header** gains a **Preset** pop-up for built-in slots. Picking a preset runs
  `mixer.load_preset`.
- **The controller surface's preset stepping** (`Session::surface_preset`) calls `BuiltinInstance::load_preset`.
  - That sets `pending_preset`, and the processor applies it.
  - `adopt_own_change` folds the values in, as it does for an Audio Unit. As for every format, it is not an undo
    step.
- `presets().current` is the preset whose values all equal the current values, else `None`.

### State save and load

- §7 covers the blob.
- The overlay holds values changed since the last capture, as for every format.
- Load order is the existing one: state first, then the overlay (spec §4 of the hosting design).

## 11. The units

All IDs are append-only and never renumbered. In the tables, "A" means automatable, "RO" read-only, "N" not
automatable, and "Log" a log taper. Gain reduction rows are read-only, never automatable, and not saved.

### 11.1 Channel EQ: `channel-eq`

A port of the reference Rust DAW's 7-band EQ. It uses RBJ-cookbook biquads (transposed direct form) in `f64`. HPF
and LPF use Butterworth Q sets for 6, 12, 18 and 24 dB per octave.

| ID | Name | Module | Range | Default | Taper | Unit |
|---|---|---|---|---|---|---|
| 1 | Input | Input | −24…24 | 0 | Lin | Db |
| 2 | HPF | High-Pass | Off, On | Off | — | — |
| 3 | HPF Freq | High-Pass | 10…2000 | 80 | Log | Hz |
| 4 | HPF Slope | High-Pass | 6, 12, 18, 24 dB/oct | 12 dB/oct | — | — |
| 5 | LF Freq | Low Shelf | 20…1000 | 100 | Log | Hz |
| 6 | LF Gain | Low Shelf | −24…24 | 0 | Lin | Db |
| 7 | LF Q | Low Shelf | 0.3…2.0 | 0.707 | Log | None |
| 8 | LMF Freq | Low Mid | 20…2000 | 250 | Log | Hz |
| 9 | LMF Gain | Low Mid | −24…24 | 0 | Lin | Db |
| 10 | LMF Q | Low Mid | 0.1…10 | 1.0 | Log | None |
| 11 | MF Freq | Mid | 100…8000 | 1000 | Log | Hz |
| 12 | MF Gain | Mid | −24…24 | 0 | Lin | Db |
| 13 | MF Q | Mid | 0.1…10 | 1.0 | Log | None |
| 14 | HMF Freq | High Mid | 500…20 000 | 4000 | Log | Hz |
| 15 | HMF Gain | High Mid | −24…24 | 0 | Lin | Db |
| 16 | HMF Q | High Mid | 0.1…10 | 1.0 | Log | None |
| 17 | HF Freq | High Shelf | 1000…20 000 | 8000 | Log | Hz |
| 18 | HF Gain | High Shelf | −24…24 | 0 | Lin | Db |
| 19 | HF Q | High Shelf | 0.3…2.0 | 0.707 | Log | None |
| 20 | LPF | Low-Pass | Off, On | Off | — | — |
| 21 | LPF Freq | Low-Pass | 1000…20 000 | 18 000 | Log | Hz |
| 22 | LPF Slope | Low-Pass | 6, 12, 18, 24 dB/oct | 12 dB/oct | — | — |
| 23 | Output | Output | −24…24 | 0 | Lin | Db |

- **Latency:** 0.
- **Skipped stages:** a band whose current and target gains are both exactly 0, a filter that is off, and in/out
  gains at exactly 0 dB are skipped. So the default settings are a bit-exact null.
- **Frequency limit:** frequencies are clamped below 0.49 × the sample rate at design time.
- **Presets:**
  - Flat
  - Low Cut (HPF on, 80 Hz, 12 dB/oct)
  - Vocal Presence (HPF 100 Hz; HMF +3 dB at 3 kHz, Q 1.0; HF +2 dB at 10 kHz)
  - Kick Punch (LF +4 dB at 60 Hz; LMF −4 dB at 350 Hz, Q 1.5; HMF +3 dB at 4 kHz)
  - Bass Clarity (HPF 30 Hz; LMF −3 dB at 250 Hz; MF +2 dB at 800 Hz)
  - Bright Air (HF +4 dB at 12 kHz)
  - Telephone (HPF 400 Hz and LPF 3 kHz, both 24 dB/oct; MF +4 dB at 1.5 kHz)

### 11.2 Reverb: `reverb`

A port of the reference Rust DAW's reverb:

- pre-delay;
- 4 allpass diffusers;
- an 8-line feedback delay network with Hadamard mixing;
- per-line RT60 gains;
- in-loop HF damping;
- slow delay modulation;
- width;
- low cut.

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Model | Room, Hall, Plate | Room | — | — | N |
| 2 | Mix | 0…100 | 30 | Lin | Percent | A |
| 3 | Pre-Delay | 0…250 | 10 | Lin | Ms | A |
| 4 | Decay | 0.1…20 | 1.5 | Log | Seconds | A |
| 5 | Size | 0…100 | 50 | Lin | Percent | A |
| 6 | HF Damping | 1000…20 000 | 6000 | Log | Hz | A |
| 7 | Diffusion | 0…100 | 70 | Lin | Percent | A |
| 8 | Width | 0…100 | 100 | Lin | Percent | A |
| 9 | Low Cut | 20…1000 | 20 | Log | Hz | A |

**Room and Plate** use the reference tunings unchanged:

| | Line delays (ms) | Diffusers (ms) | Modulation |
|---|---|---|---|
| Room | 23.13, 27.71, 31.87, 36.29, 41.33, 45.67, 51.09, 56.93 | 4.71, 3.59, 12.73, 9.31 | 0.25 ms at 0.7 Hz |
| Plate | 13.71, 17.93, 21.07, 24.73, 28.31, 32.89, 36.13, 40.31 | 3.13, 4.27, 7.93, 11.29 | 0.4 ms at 1.1 Hz |

**Hall** is new tuning, which the owner checks by ear:

| | Line delays (ms) | Diffusers (ms) | Modulation |
|---|---|---|---|
| Hall | 43.73, 51.37, 59.71, 67.29, 75.83, 83.11, 91.67, 101.39 | 7.13, 5.29, 17.41, 13.07 | 0.5 ms at 0.4 Hz |

- **Memory:** delay memory is sized in `prepare` for the longest model at Size 100 (the reference's
  `SIZE_MAX = 1.6`) plus 250 ms of pre-delay.
- **Mix:** `dry·(1−m) + wet·m`. At Mix 0 the dry path is a bit-exact null.
- **Tail:** `Tail::Frames(round(sr·(1.6·decay + pre_delay)))` at activation.
- **Presets:**
  - Small Room (Room, decay 0.6 s, size 30)
  - Big Room (Room, decay 1.4 s, size 80)
  - Hall (Hall, decay 2.2 s)
  - Long Hall (Hall, decay 4.5 s, pre-delay 30 ms)
  - Bright Plate (Plate, decay 1.8 s, damping 12 kHz)
  - Dark Plate (Plate, decay 2.5 s, damping 3.5 kHz)
  - Short Ambience (Room, decay 0.3 s, diffusion 90, mix 20)

  Presets do not set Mix to 100. The Co-Producer sets that on a bus.

### 11.3 Delay: `delay`

The reference's modulated delay, plus:

- tempo sync;
- ping-pong;
- a low cut in the loop (new code).

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Sync | Off, On | On | — | — | A |
| 2 | Division | see below | 1/4 | — | — | A |
| 3 | Time | 1…4000 | 375 | Log | Ms | A |
| 4 | Feedback | 0…95 | 35 | Lin | Percent | A |
| 5 | Mix | 0…100 | 25 | Lin | Percent | A |
| 6 | Ping-Pong | Off, On | Off | — | — | A |
| 7 | Low Cut | 20…2000 | 80 | Log | Hz | A |
| 8 | High Cut | 1000…20 000 | 8000 | Log | Hz | A |
| 9 | Mod Rate | 0.05…5 | 0.5 | Log | Hz | A |
| 10 | Mod Depth | 0…100 | 0 | Lin | Percent | A |

**Divisions**, with their length in quarter notes:

| Index | Division | Quarters |
|---|---|---|
| 0 | 1/32 | 0.125 |
| 1 | 1/16 triplet | 1/6 |
| 2 | 1/16 | 0.25 |
| 3 | 1/16 dotted | 0.375 |
| 4 | 1/8 triplet | 1/3 |
| 5 | 1/8 | 0.5 |
| 6 | 1/8 dotted | 0.75 |
| 7 | 1/4 triplet | 2/3 |
| 8 | 1/4 | 1 |
| 9 | 1/4 dotted | 1.5 |
| 10 | 1/2 triplet | 4/3 |
| 11 | 1/2 | 2 |
| 12 | 1/2 dotted | 3 |
| 13 | 1/1 | 4 |

The choice texts are these words exactly, so the Co-Producer reads and sets them in plain words.

- **Mix:** `dry·(1−m) + wet·m`. At Mix 0 the output is a bit-exact null.
- **Ping-pong:** the input is summed to mono into the left line, the left line feeds the right, and the right
  feeds the left.
- **Presets:**
  - Slapback (Sync off, 110 ms, feedback 10, mix 25)
  - Quarter (Sync, 1/4, feedback 35)
  - Dotted Eighth (Sync, 1/8 dotted, feedback 40)
  - Ping-Pong Eighths (Sync, 1/8, ping-pong on)
  - Tape Echo (Sync off, 320 ms, feedback 50, low cut 150 Hz, high cut 3.5 kHz, mod 0.4 Hz depth 30)
  - Long Throw (Sync, 1/2, feedback 55, mix 20)

### 11.4 Utility: `utility`

| ID | Name | Range | Default | Unit |
|---|---|---|---|---|
| 1 | Gain | −60…24 | 0 | Db |
| 2 | Balance | −100…100 | 0 | Percent |
| 3 | Width | 0…200 | 100 | Percent |
| 4 | Mono | Off, On | Off | — |
| 5 | Invert Left | Off, On | Off | — |
| 6 | Invert Right | Off, On | Off | — |
| 7 | Swap | Off, On | Off | — |
| 8 | Channel Mode | Stereo, Mid Only, Side Only | Stereo | — |
| 9 | DC Filter | Off, On | Off | — |

All parameters are automatable and linear.

**Processing order:**

1. Swap.
2. Invert.
3. Channel Mode:
   - Mid Only: `L = R = (L+R)/2`;
   - Side Only: `L = (L−R)/2`, `R = −L`.
4. Width: `S ·= w/100`.
5. Mono.
6. Balance.
7. Gain.
8. DC filter: a one-pole high-pass at 5 Hz.

**Balance** is not the mixer's pan.

- The mixer's pan is constant power with −3 dB at centre (`core_model::mixer::pan_gains`).
- Balance is unity at centre: with `θ = (b/100+1)·π/4`, `L·min(1, √2·cos θ)` and `R·min(1, √2·sin θ)`.
- The manual says so.

A stage at its neutral value is skipped, so the defaults are a bit-exact null.

**Presets:**

- Mono
- Swap L/R
- Flip Polarity (both inverted)
- −6 dB Pad
- Mid Only
- Side Only
- Wide (width 150)

### 11.5 Limiter: `limiter`

A port of the sister library's look-ahead true-peak limiter:

- 5 ms look-ahead;
- a min-hold, then a moving-average gain;
- the detector delayed by the polyphase interpolator's 8 frames;
- 4× true-peak estimation at 44.1/48 kHz (`true_peak_factor`).

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Input Gain | 0…24 | 0 | Lin | Db | A |
| 2 | Ceiling | −24…0 | −1.0 | Lin | Db | A |
| 3 | Release | 1…1000 | 60 | Log | Ms | A |
| 4 | True Peak | Off, On | On | — | — | A |
| 5 | Gain Reduction | −40…0 | 0 | Lin | Db | RO |

- **Latency is fixed:** `round(0.005·sr) + 8` frames, whatever True Peak is set to, so a toggle never restarts.
  That is 229 at 44.1 kHz, 248 at 48 kHz, 488 at 96 kHz and 968 at 192 kHz.
- **Presets:**
  - Master −1 dBTP (true peak on, ceiling −1)
  - Master −0.3 dB (true peak off, ceiling −0.3)
  - Loud (input +6, ceiling −0.5, release 30)
  - Safety (ceiling −0.1, release 200)
  - Gentle (release 300)

### 11.6 Compressor: `compressor`, with key input

A port of the sister library's keyed compressor:

- feed-forward;
- log-domain soft knee;
- one-pole ballistics on the gain;
- stereo-linked detection, where the loudest channel drives one common gain.

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Threshold | −60…0 | −20 | Lin | Db | A |
| 2 | Ratio | 1…30 | 4 | Log | Ratio | A |
| 3 | Knee | 0…24 | 6 | Lin | Db | A |
| 4 | Attack | 0.01…300 | 10 | Log | Ms | A |
| 5 | Release | 1…3000 | 100 | Log | Ms | A |
| 6 | Makeup | −40…40 | 0 | Lin | Db | A |
| 7 | Auto Makeup | Off, On | Off | — | — | A |
| 8 | Detector | Peak, RMS | Peak | — | — | A |
| 9 | SC High-Pass | 20…500 | 20 | Log | Hz | A |
| 10 | Mix | 0…100 | 100 | Lin | Percent | A |
| 11 | Gain Reduction | −40…0 | 0 | Lin | Db | RO |

- **Auto Makeup** adds `−0.5 · threshold · (1 − 1/ratio)` dB.
- **SC High-Pass:** at exactly 20 Hz the detector filter is bypassed.
- **The key** drives the detector **only while the slot has a sidechain routed** (`ProcessCtx.sidechain_routed`).
  Otherwise the processed signal does.
- **Presets:**
  - Gentle Bus (−18, 2:1, 30/200 ms, auto makeup)
  - Vocal (−24, 3:1, 5/100 ms)
  - Drum Smash (−30, 10:1, 1/60 ms, mix 50)
  - Bass Glue (−20, 4:1, 20/150 ms)
  - Sidechain Pump (−30, 8:1, 1/150 ms; needs a key)

### 11.7 Modulation: `modulation`

The reference Rust DAW's chorus, flanger and phaser in one unit, with a Mode switch (owner question Q1). Its
modulated delays use **cubic Hermite** interpolation, which is new and replaces the reference's linear
interpolation.

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Mode | Chorus, Flanger, Phaser | Chorus | — | — | N |
| 2 | Rate | 0.02…10 | 0.8 | Log | Hz | A |
| 3 | Sync | Off, On | Off | — | — | A |
| 4 | Division | as Delay's | 1/1 | — | — | A |
| 5 | Depth | 0…100 | 50 | Lin | Percent | A |
| 6 | Delay | 0.1…30 | 12 | Lin | Ms | A |
| 7 | Feedback | −95…95 | 0 | Lin | Percent | A |
| 8 | Stages | 2, 4, 6, 8, 12 | 6 | — | — | A |
| 9 | Centre | 100…4000 | 800 | Log | Hz | A |
| 10 | Spread | 0…100 | 100 | Lin | Percent | A |
| 11 | Mix | 0…100 | 50 | Lin | Percent | A |

- **Mode use:** Delay is used by Chorus and Flanger; Stages and Centre by Phaser.
- **Spread** sets the right LFO's phase offset, 0–180°.
- **Sync** sets one LFO cycle to the Division at the block's tempo.
- **Mix 0** is a bit-exact null.
- **Presets:**
  - Classic Chorus
  - Wide Chorus (spread 100, depth 70)
  - Jet Flange (Flanger, delay 2 ms, feedback 60, rate 0.2)
  - Slow Phase (Phaser, rate 0.25, 6 stages)
  - Vibrato (Chorus, mix 100, depth 30, delay 5)
  - Synced Phase (Phaser, sync, 1/2)

### 11.8 Gate: `gate`, with key input

A port of the sister library's keyed gate, plus hysteresis (new).

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Threshold | −90…0 | −40 | Lin | Db | A |
| 2 | Hysteresis | 0…12 | 3 | Lin | Db | A |
| 3 | Ratio | 1…100 | 10 | Log | Ratio | A |
| 4 | Range | 0…90 | 60 | Lin | Db | A |
| 5 | Attack | 0.01…100 | 1 | Log | Ms | A |
| 6 | Hold | 0…2000 | 50 | Lin | Ms | A |
| 7 | Release | 1…3000 | 150 | Log | Ms | A |
| 8 | SC High-Pass | 20…2000 | 20 | Log | Hz | A |
| 9 | SC Low-Pass | 1000…20 000 | 20 000 | Log | Hz | A |
| 10 | Gain Reduction | −90…0 | 0 | Lin | Db | RO |

- **Hysteresis:** the gate opens when the detector reaches the threshold and closes below
  `threshold − hysteresis`.
- **Side-chain filters:** the high-pass is bypassed at exactly 20 Hz, and the low-pass at exactly 20 000 Hz.
- **The key** is used as for the compressor.
- **Presets:**
  - Drum Gate (−30, hold 20, release 80)
  - Noise Gate (−50, range 40)
  - Gentle Expander (ratio 2, range 15)
  - Keyed Trance Gate (−30, attack 0.1, hold 0, release 30; needs a key)

### 11.9 Saturator: `saturator`

The reference Rust DAW's waveshaper, plus a **new 2×/4× oversampler**.

- The oversampler uses linear-phase 31-tap halfband FIR stages: Kaiser window, β = 8.0, cut-off at a quarter of
  each stage's output rate.
- The sister library's `oversample.rs` is a true-peak interpolator only, not an up/down oversampler, so this is new
  GPL code. It may reuse the ported Kaiser-sinc design function.

| ID | Name | Range | Default | Taper | Unit | Auto |
|---|---|---|---|---|---|---|
| 1 | Drive | 0…36 | 6 | Lin | Db | A |
| 2 | Curve | Soft, Tape, Tube, Hard | Soft | — | — | A |
| 3 | Asymmetry | 0…100 | 0 | Lin | Percent | A |
| 4 | Tone | 1000…20 000 | 20 000 | Log | Hz | A |
| 5 | Mix | 0…100 | 100 | Lin | Percent | A |
| 6 | Output | −24…12 | 0 | Lin | Db | A |
| 7 | Oversampling | Off, 2×, 4× | 2× | — | — | N (affects latency) |

**The shaper.** With `u = g·x + b`, `g = 10^(drive/20)` and `b = 0.5·asymmetry/100`, the output is
`y = f(u) − f(b)`, where `f` is:

| Curve | `f(u)` |
|---|---|
| Soft | `tanh u` |
| Tape | `(2/π)·atan(π/2·u)` |
| Tube | `tanh u` for `u ≥ 0`; `tanh(0.7u)/0.7` for `u < 0` |
| Hard | `clamp(u, −1, 1)` |

- **Wet path:** a 5 Hz DC blocker, then the Tone low-pass. Tone at exactly 20 kHz is bypassed.
- **Latency:**
  - Off: 0 frames;
  - 2×: 15 frames;
  - 4×: 23 frames. The 4× path is padded by 2 high-rate samples so the round trip is a whole number of frames.
- **The dry path** is delayed by the same latency, so Mix 0 equals the input delayed by the latency, bit-exact.
- **Changing Oversampling** sets the wanted latency. The instance's `idle()` reports a restart, and the host
  re-activates the instance with the new latency. PDC follows.
- **Presets:**
  - Warm (Soft, drive 6)
  - Tape-ish (Tape, drive 9, tone 12 kHz)
  - Crunch (Hard, drive 18, mix 70)
  - Bass Grit (Tube, drive 12, asymmetry 30)
  - Lo-Fi-ish (Hard, drive 24, tone 4 kHz, oversampling Off)

## 12. The editor: generic first, panels later

- **`editor() = None` for every built-in**, so the plug-in window shows the **existing generic list** under its
  37-point header, with Bypass and Learn.
- **The list gains:**
  - **value text** from `param_text`, with units;
  - **log-tapered sliders** through `ParamScale`;
  - **choice rows** as a pop-up menu of the choice texts instead of a slider. Each pick is one undo step on the
    existing `set_param` path.
  - **read-only rows** (gain reduction) shown as a level bar and value. The existing `read_only` flag makes them
    non-editable.
  - **a Preset pop-up** in the header for built-in slots.
- **The browser and insert menus** show a **Built-in** folder first. Its maker section is "VizDAW" and its rows are
  in name order.
  - The rows are synthetic, from `Catalog::browser` (path `builtin:<id>`). They are never scanned, disabled or
    format-switched.
  - The Plugin Manager does not list them.
- **Custom panels** (planned for 27.3, moved to 27.2 by the owner on 2026-12-21, for all nine units: see
  `2026-12-21-plugin-panels-design.md`):
  - a shared gain-reduction meter and transfer curve for the Compressor, Limiter and Gate;
  - an EQ curve for the Channel EQ, from the ported analytic biquad response;
  - light panels for the Reverb (decay graph) and Delay (division grid).

## 13. Sidechain, tempo sync, latency and the default EQ

**Sidechain.** This is the existing routing, with no new UI.

- `mixer.set_sidechain` sets `PluginSlot.sidechain`.
- The graph delivers the aligned post-fader key to `PluginEffect::process_block`.
- `PluginInfo.sidechain_input()` makes the strip show its selector.
- The only addition is `ProcessCtx.sidechain_routed`, so an unrouted key never drives a detector. The adapter
  zero-fills that buffer today, which would otherwise read as "key silent", and a gate would stay shut.

**Tempo sync.**

- `BlockInfo.tempo_bpm` is computed per block from the song's tempo map at the block's first frame
  (`Renderer::block_info`), when playing and when stopped.
- The Delay's synced time is `60/bpm · quarters` seconds, clamped to **4.0 s**, the delay memory's length. That is
  exact for every division at 60 bpm and above.
- Tempo changes glide the time like tape, by the read-speed rule of §10 (amended during build). Locating does not
  reset the delay memory.
- The Modulation's synced LFO rate glides over 20 ms on a tempo change (amended during build) and is held in Rate's
  0.02–10 Hz range, with no 4 s cap. Its phase is free-running, not locked to `beats`.
- With no song schedule, `BlockInfo` gives 120 bpm.

**Latency and PDC.**

- Latency is read at activation (`PluginInfo.latency` → `PluginEffect::latency`), and PDC compensates as for any
  plug-in. A bypassed insert keeps its latency.
- The Limiter has a fixed latency (§11.5). The Saturator restarts on an Oversampling change (§11.9). Every other unit
  has 0.
- The bounce renders the same as live: `NoOfflineMode`, the same code and no randomness.
- **Tail and silence.** The bounce stops at the first quiet stretch below `TAIL_THRESHOLD` (−96 dBFS), or at the
  user's tail cap, so the Reverb and Delay must decay to true zero. The denormal flush guarantees this, and the
  tests pin it.

**Channel EQ as the default.** In `core-ffi/src/bundled.rs`:

- **No choice** (`None`) now means Channel EQ, on every system.
- **A chosen EQ that is unusable** falls back to Channel EQ, with the note "‹name› is not available, so new
  channels get Channel EQ."
- **Multi-Q** is an ordinary choice in "EQ for new channels" wherever its bundle is usable (macOS, Linux). It is no
  longer excluded from `eq_choices`.
- **"Put an EQ on new channels"** no longer needs the Multi-Q bundle (`bundled_eq_name`).
- `plugins.default_eq` takes `builtin:channel-eq`, `multi-q` or any installed effect.
- **The starter project** stand-in is the default EQ. Today that is Channel EQ, which takes the place of the first
  unusable effect, instead of Multi-Q.

**Songs with Multi-Q, opened on Windows** (or anywhere its bundle is missing):

- The slot stays Multi-Q: a placeholder whose reason is the existing one.
- Audio passes unprocessed, its state blob and overlay are kept, and a save writes them back unchanged.
- So the song sounds right again on macOS and Linux.
- The EQ slot's existing **Replace…** picks Channel EQ by hand. It starts flat, and VizDAW never converts silently.
- The manual's Mixer page says this.

## 14. Licence duties

**Licence choice.** Both upstreams are "MIT OR Apache-2.0". We take them under **MIT**, which is compatible with
GPL-3.0.

**What is ported:**

| From | Commit | Files |
|---|---|---|
| The reference Rust DAW | `df036095` | `crates/dsp/src/biquad.rs`, `util.rs` (delay line, flush), `plugins/eq.rs`, `plugins/reverb.rs`, `plugins/modulation.rs`, `plugins/harmonic.rs` (saturator), `plugins/utility.rs` (gain, invert, DC) |
| Its sister DSP library | `46f9f8ef` | `crates/audio-dsp/src/effects/dynamics.rs` (keyed compressor, keyed gate, limiter), `oversample.rs` (Kaiser-sinc polyphase interpolator) |

**Where the notices live:**

- `scripts/licence-texts/dsp-port-a/` (the reference Rust DAW) and `scripts/licence-texts/dsp-port-b/` (the sister
  library). Each holds:
  - `LICENSE`: the upstream MIT text with its copyright line, as published;
  - `SOURCE`: the repository URL, the commit, each ported file, our file, and what changed.
- These two folders and the generated `THIRD-PARTY.txt` are the **only** places the upstream names appear.
- **Source headers** in ported files say only:

  ```
  // Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-<a|b>/SOURCE.
  ```

**The notices script:**

- `scripts/third-party-notices.sh` gains a hand-listed section, `Ported DSP code (crates/core-dsp)`, following
  "Interface controls". It uses `need(...)` on both `LICENSE` files and checks that each `SOURCE` has a `url` and
  a `commit` line.
- CI's notices step adds `grep -q '^Ported DSP code ' "$out"`.

**The crate's licence:** `core-dsp` is `GPL-3.0-only` with no dependencies, so the allow-list needs no change.

**Windows (a gap that exists today, closed here because ported code adds a duty):**

- The Windows CI job generates
  `scripts/third-party-notices.sh --target x86_64-pc-windows-msvc target/third-party/THIRD-PARTY.txt`.
- `windows-dist.sh` copies it to `licences\THIRD-PARTY.txt`.
- `vizdaw-app/src/licences.rs::bundled_folder` gains the Windows rule `<exe dir>\licences`.
- This is verified on Windows CI only.

**Multi-Q:** its AGPL folder and Licences line are unchanged on macOS and Linux.

## 15. Co-Producer coverage

- **References.**
  - `plugin_ref` (`core-control/src/registry.rs`) accepts `builtin:<id>` with a non-empty rest.
  - `resolve_plugin` (`core-ffi/src/mixer_chores.rs`) resolves it through the `core-dsp` registry:
    - an unknown ID is refused: "No built-in effect is ‹x›.";
    - for an instrument command: "‹Name› is an effect, not an instrument.".
  - `plugin_ref_text` gives `builtin:<id>`.
  - This applies to `mixer.add_insert`, `replace_insert`, `set_eq`, `plugins.default_eq` and the starter project.
- **`list_plugins` (`co_producer_plugins`).**
  - The nine built-ins come first:
    - `format: "built_in"`;
    - `status: "ok"`;
    - `usable: true`;
    - a new `category` field: `eq | dynamics | reverb | delay | modulation | distortion | utility`, and `""` for
      catalogue plug-ins.
  - This closes the backlog row asking for categories.
  - Multi-Q stays listed where usable.
- **`plugin_params` (`co_producer_params`).**
  - `ParamRow` carries `taper`, `unit`, `choices` and `text`.
  - `CoProducerParamsRow` gains `presets: Vec<String>`, which lists names for built-ins and is empty for others.
  - Gain reduction is a read-only row, so the Co-Producer can report "about 4 dB of reduction".
- **`mixer.load_preset {slot, preset}`.**
  - It is new and in `MIXER_IDS` and `TRANSLATED`, class Change.
  - It asks on the composer's strips and applies on the Co-Producer's own, as `mixer.set_param` does.
  - Its preview equals its apply.
- **`mixer.set_sidechain`** already exists. It is now useful for the Compressor and the Gate.
- **Recipes** (`vizdaw-mcp/src/recipes.rs`):
  - `NO_FITTING` becomes "If list_plugins has no fitting third-party effect, use VizDAW's built-in one (builtin:…)
    and say so."
  - `mix_drums` names `builtin:channel-eq` and `builtin:compressor`.
  - `shared_reverb` names `builtin:reverb` at Mix 100.
  - `delay_into_reverb` names `builtin:delay` at Mix 100.
  - `parallel_compression` names `builtin:compressor` (Drum Smash, Mix 100).
  - A new recipe, `master_limiter` ("Keep the master from clipping"), uses `builtin:limiter` "Master −1 dBTP" on
    the master. That needs a yes, because the master is the composer's.
- **Ledger counts** rise as named in the plan:
  - `COMMANDS.len()`;
  - `MIXER_IDS.len()`;
  - `PREVIEWABLE.len()`;
  - the recipe count.

## 16. Manual pages

The pages go on branch `help-manual` in `vizdaw-help/docs/manual/`, one page per topic, with front matter
`title / topic / commands`. They carry `status: upcoming` until `plugin-suite` merges.

**New pages.** There is one per unit:

- `channel-eq.md`
- `reverb.md`
- `delay.md`
- `utility.md`
- `limiter.md`
- `compressor.md`
- `modulation.md`
- `gate.md`
- `saturator.md`

There is also an overview page, `built-in-effects.md`, covering:

- the Built-in folder;
- the generic window;
- choice and preset menus;
- latency;
- Live = bounce.

**Each unit page has:**

- what the unit is for;
- every parameter with its unit, range, default and ID;
- its presets;
- its latency;
- its Co-Producer reference (`builtin:<id>`) and the commands it uses: `mixer.add_insert`, `mixer.set_param`,
  `mixer.load_preset`, and `mixer.set_sidechain` for keyed units.

**Updated pages:**

- `instruments-and-plug-ins.md`: the Built-in folder;
- `mixer.md`:
  - Channel EQ as the default;
  - Multi-Q as an extra on macOS and Linux;
  - Multi-Q songs on Windows;
- `co-producer.md`: built-in references, `mixer.load_preset`, categories;
- `index.md`;
- `COVERAGE.md`: one more command, with the `mixer.load_preset` row.

**Testing docs:**

- **The owner's listening checks** go in `docs/testing/manual-checks.md`, in a new section "Built-in effects (any
  system)". There is one row per unit, plus the Windows default-EQ row and the Multi-Q-on-Windows row.
- **The controller's screen checks** go in `controller-checks.md`:
  - the Built-in folder;
  - choice pop-ups;
  - the Preset pop-up;
  - log sliders;
  - the gain-reduction row.

## 17. Where the proposal was wrong (checked against the code)

1. **Song format.**
   - It said "format 15", from a base of 14.
   - The code at `f04dbdf2` is already v15 (MIDI FX), and `midi-regions` makes v16.
   - The suite is **v17**.
2. **Factories.** "Live, offline and bounce each have their own factory" is wrong.
   - There is one `InsertFactory` implementation, `ShelfFactory`.
   - The bounce uses a second `PluginHost` (`core-ffi/src/plugins.rs`, `set_offline_render(true)`) with the same
     factory type.
   - Registering `BuiltinFormat` in `PluginHost::new` covers all of them.
3. **Splitting automation for sample accuracy.** The proposal put this in the adapter.
   - `adapt.rs` already hands the processor a frame-sorted `params_in` (plain values) per block.
   - The built-in processor splits at those frames itself. No host change is needed.
4. **The Saturator's oversampler.** "Add the sister library's polyphase oversampler" is wrong.
   - The sister library's `oversample.rs` is a **true-peak interpolator** (`PolyphaseBank` / `Interpolator::push_peak`)
     with no decimator.
   - The up/down oversampler is new code.
5. **The Limiter's latency.** "Fixed latency (1.5 ms or more)" describes the reference Maximizer.
   - The true-peak limiter the proposal recommends has **5 ms** of look-ahead plus an 8-frame detector delay.
6. **Tail.** "`tail_samples` maps to `Tail` for bounces" is wrong.
   - Nothing reads `PluginInfo.tail` today.
   - The bounce ends on its −96 dBFS silence detector or on the tail cap.
   - So true-zero decay matters, and the reported tail does not.
7. **Linear sliders.** The proposal does not note that:
   - the generic list and automation map **linearly** between 0–1 and the plain range (`param_plain`,
     `PluginWindowModel::normalised`);
   - the list shows raw numbers.

   Log tapers, units and choice texts are plumbing this suite needs.
8. **The key input.** Not noted in the proposal: `PluginEffect` zero-fills an unrouted sidechain. A unit cannot
   tell "no key routed" from "key silent" without the new `sidechain_routed` flag.

## 18. Tests

**Per unit, in `core-dsp/tests/<unit>.rs`, using `core_dsp::testing`** (feature `testing`). The helpers are:

- `impulse`, `sine`, `noise(seed)`;
- `goertzel_db`;
- `peak_db`, `rms_db`;
- `render(unit, blocks, events)`.

The tests:

- **Null tests**, bit-exact:
  - Channel EQ and Utility at their defaults;
  - Reverb, Delay and Modulation at Mix 0;
  - Saturator at Mix 0 equals the input delayed by its latency;
  - Compressor at Ratio 1 is within 1e-6.
- **Impulse response:**
  - Delay echoes at exactly the division's frames at 120 bpm (1/4 → 24 000 frames at 48 kHz);
  - Limiter and Saturator latencies are exactly as listed;
  - Reverb tail is bounded.
- **Frequency response:**
  - Channel EQ peak +6 dB at 1 kHz reads +6.0 ± 0.1 dB there;
  - HPF 12 dB/oct at 100 Hz reads −3.0 ± 0.2 dB at 100 Hz, and ≤ −23 dB at 25 Hz.
- **Dynamics:**
  - compressor steady state: a −10 dBFS peak sine at −20/4:1 with knee 0, attack 1 ms and release 500 ms gives
    −17.5 ± 0.5 dBFS;
  - a key routed versus not routed;
  - the gate closes to its Range ± 1 dB;
  - hysteresis stops chatter;
  - the limiter's sample peak is ≤ the ceiling at block sizes {1, 7, 64, 512, 4096};
  - the limiter's true peak (independent 4× check) is ≤ ceiling + 0.6 dB.
- **Denormals and silence:**
  - after an impulse and 10 s of silence, every output sample is 0.0 or a normal number (never subnormal);
  - output is exactly 0.0 by the stated time;
  - the Reverb (decay 1 s) is below −96 dBFS after 2.1 s.
- **NaN guards:**
  - NaN or ∞ in the input or key never reaches the output;
  - one second later the output is finite and normal;
  - hostile parameter values (NaN, ±∞, out of range) give finite output.
- **Parameter smoothing:**
  - a Gain step of −12 dB lands exactly after round(0.02·sr) frames;
  - no step between neighbouring samples exceeds the ramp's slope plus 1e-6;
  - the Delay time glide has no discontinuity bigger than the input's.
- **Block-size invariance:** 3 s of noise with automation events at fixed frames, through block sizes
  {1, 17, 64, 480, 4096}, gives bit-identical output for every unit.
- **Property fuzz** (`proptest`): random parameters, events and block sizes, for every unit. The output is always
  finite and at most the input's peak + the unit's `max_gain_db` + 6 dB (amended during build; was ≤ +24 dBFS). Existing `.proptest-regressions` files are never overwritten.
- **RT:** zero allocations (`rt_alloc.rs`), and no locks (a source scan).
- **Presets:** every preset value is in range, every preset's name passes `names.rs`, and preset names are unique
  within a unit.

**Host, model, app and Co-Producer tests** are named in the plan:

- the state round trip;
- the placeholder for an unknown ID;
- a v16 → v17 open;
- restart on Oversampling;
- `sidechain_routed`;
- linear taper unchanged (bit-identical);
- default-EQ resolution on each system;
- Multi-Q-on-Windows save preserves the slot;
- the Co-Producer preview equals the apply;
- the names scan widened to `core-dsp/src` and `core-host/src/builtin`.

## 19. Owner questions

- **Q1. Modulation.** One "Modulation" unit with a Chorus/Flanger/Phaser mode (designed here), or three separate
  units? Three units mean three IDs and three pages.
- **Q2. User presets.** 27.2 ships factory presets only. Is "Save Preset… / Load Preset…" for 27.3 acceptable?
- **Q3. Panels.** Is the generic parameter window (with units, choice menus, presets and a gain-reduction row)
  acceptable for the 27.2 release, with the EQ-curve and gain-reduction panels in the symbiotic-design look in
  27.3?
