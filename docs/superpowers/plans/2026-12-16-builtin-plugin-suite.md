# Built-in Plug-in Suite Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Ship nine native Rust effects in VizDAW 27.2.0, identical on macOS, Linux and Windows, with Channel EQ as the default EQ everywhere. The nine are:

- Channel EQ
- Reverb
- Delay
- Utility
- Limiter
- Compressor
- Modulation
- Gate
- Saturator

**Architecture:**
- **DSP:** a host-neutral crate, `core-dsp`, holds the DSP. It has no dependencies and works on planar `f32`. It has static parameter tables, presets and a registry.
- **Hosting:** `core-host/src/builtin/` adapts it to the existing `PluginInstance` / `AudioProcessor` seam through a new `PluginFormat::Builtin`, saved in song format v17. That way the shelf, PDC, automation, bounces, plug-in windows and Co-Producer work as for any plug-in.
- **Parameters:** log tapers, units and choice texts become part of `ParamInfo` and of the automation mapping.

**Tech Stack:** Rust 2024 workspace. Crates:
- new: `core-dsp`;
- existing: `core-model`, `core-host`, `core-engine` (dev-only, for `rt_check`), `core-ffi`, `core-control`, `core-io`, `vizdaw-app`, `vizdaw-gpui`, `vizdaw-mcp`.

**Spec:** `docs/superpowers/specs/2026-12-16-builtin-plugin-suite-design.md`. It is binding. Read it with this plan. Parameter tables, presets and exact values are in its §11. The tasks cite them and do not copy them.

## Global Constraints

**Rebase**
- Tasks 1–2 may run on the branch as cut (`f04dbdf2`, format v15).
- **Before Task 3:** `midi-regions` (format v16) must be merged into `next`, and `plugin-suite` rebased onto `origin/next`. Task 3 then adds v17.

**Song format**
- `VERSION = 17`, and `migrate_v16_to_v17` is the identity. After the bump, regenerate `fixtures/demo.vizdaw` with `cargo run -p vizdaw-play -- --write-demo`. Its offline log (`fixtures/demo.offline.txt`) must not change.

**Fixed IDs**
- Unit IDs (`PluginRef.id`, format `builtin`):
  - `channel-eq`
  - `compressor`
  - `delay`
  - `gate`
  - `limiter`
  - `modulation`
  - `reverb`
  - `saturator`
  - `utility`
- Vendor `"VizDAW"`, version `"1"`. Parameter IDs are spec §11's, starting at 1, append-only.

**Names**
- No name from `crates/core-control/tests/names.rs` anywhere: code, UI, commands, presets, docs or commit messages.
- The **name check** for files the test does not scan (docs, scripts). Run it from the `vizdaw-plugins` worktree. It prints nothing and exits 1 when the files are clean:

  ```
  pat=$(sed -n '/^const NAMES/,/^];/p' crates/core-control/tests/names.rs | grep -v '^ *//' | grep -o '"[^"]*"' | tr -d '"' | paste -sd'|' -)
  grep -nwE "$pat" <files>
  ```
- The upstream projects' names appear only in `scripts/licence-texts/dsp-port-{a,b}/` and the generated `THIRD-PARTY.txt`.
- In prose, write "the reference Rust DAW" and "its sister DSP library". Third-party plug-ins are "plug-in A/B/C/D".

**Ported code**
- Ported code is MIT. Each ported file starts with exactly this header:

  ```
  // Ported from MIT-licensed code; see scripts/licence-texts/dsp-port-a/SOURCE.
  ```

  Use `dsp-port-b` for the sister library.
- Never read or copy Multi-Q or any AGPL source. Never read `~/workspace/Suno2Logic`.
- Each port adds its `# ported:` line to that folder's `SOURCE`. The format is:

  ```
  # ported: <upstream path> -> <our path>: <what changed>
  ```

**Real-time rules**
- Nothing reachable from `Effect::process`, `set_param`, `reset` or `gain_reduction_db`, or from `BuiltinProcessor::process`, may:
  - allocate or free;
  - lock;
  - block;
  - log;
  - do I/O.
- `core-dsp` has no dependencies, and these lints:

  ```rust
  #![forbid(unsafe_code)]
  #![cfg_attr(not(test), deny(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing, clippy::panic))]
  ```

- Denormals are flushed by the code itself, because VizDAW sets no FTZ. The flush rule: `|x| < 1e-15` or non-finite becomes `0.0`.
- Biquad coefficients and states are `f64`.

**Determinism**
- Control-rate work runs every 16 frames, counted from `reset`. Never count from the start of a block.
- Same input and same events must give bit-identical output at any block size.

**Smoothing (spec §10)**
- Gain, mix, width and balance: a 20 ms linear ramp that lands exactly on the target.
- Delay time: a 100 ms glide.
- Structural choices: 10 ms out, switch, 10 ms in.

**Build host: the Linux test box** (`ssh 192.168.1.192`)
- Before each run, sync the working tree from the Mac worktree:

  ```
  rsync -a --delete --exclude target --exclude .git /Users/lattawb/workspace/vizdaw-plugins/ 192.168.1.192:/mnt/hdd3tb/vizdaw-plugins/
  ```

- On the box:

  ```
  export PATH="$HOME/.cargo/bin:$PATH" CARGO_TARGET_DIR=/mnt/hdd3tb/target-plugins
  ```

- Build and test one crate at a time (`cargo test -p <crate> --test <file> [filter]`; one name filter per run). Never build the whole workspace. Run `du -sh $CARGO_TARGET_DIR` after a task's last build.
- Commit in the Mac worktree.
- Checks marked **[macOS CI]** or **[Windows CI]** cannot run on the box. They are left to CI on the PR.

**Every task ends with these, clean, before its commit:**

```
cargo fmt --check
cargo clippy -p <touched crates> --all-targets -- -D warnings
```

- CI stops at `cargo fmt --check`.

**Test rules**
- Never overwrite or delete `.proptest-regressions` files.
- Never use `git stash`.
- Don't edit `docs/testing/bugs.md`. Don't touch `LICENSE`. Keep `split-debuginfo = "packed"`.

**Subagents**
- No GUI app launches, no `auval`, and never run the app against the real home directory.

**Ledger tests that pin counts**
- `core-control/tests/commands.rs::the_registry_has_unique_ids_and_answers_dialogs_by_parameter` (`COMMANDS.len()`)
- `core-control/tests/co_producer.rs::every_command_has_the_spec_class` (class lists)
- `core-control/tests/co_producer.rs::mixer_commands_have_their_class` (`MIXER_IDS.len()`)
- `core-control/tests/co_producer.rs::creative_commands_have_their_class` (`PREVIEWABLE.len()`)
- `vizdaw-mcp/tests/server.rs::recipes_are_a_tool_and_prompts` (recipe count)

A task that adds an ID bumps these, and appends "plugin-suite Task N adds <ids>" to the reason text.

**Commit trailers (every commit)**

```
Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
```

**Test-only unit**
- `test-gain` exists only with `core-dsp`'s `test-units` feature, so it is never in a shipped build.
- Crates whose tests use it add `core-dsp = { path = "../core-dsp", features = ["test-units"] }` to `[dev-dependencies]`. Those crates are `core-host`, `core-ffi`, `vizdaw-app`, `vizdaw-gpui` and `vizdaw-mcp`.

**Other rules**
- Never push.
- A test body written below as a comment is that test's specification. The implementer writes real setup and assertions that can fail. A reviewer rejects an assert-free test.

## Review Focus

1. **A song saved with a built-in and opened again: the sound must not change.**
   - Every value must survive the round trip: Model, Division, Oversampling.
   - The overlay must apply after the state.
   - A Saturator saved at 4× must come back with 23 frames of latency on the first activation, not after a restart.
   - Pinned in Task 4: `state_round_trip_restores_every_value_and_latency`.
2. **A sidechain that is routed, then removed, while playing.**
   - The Compressor and Gate must fall back to their own input the next block.
   - They must not stay ducked or shut on a zero-filled key.
   - Pinned in Task 4 (`unrouted_key_never_reaches_the_effect`) and Task 14 (`removing_the_key_returns_to_internal_detection`).
3. **A tempo map with a jump (120 → 60 bpm) under a synced Delay, and a bounce of the same.**
   - The echoes must follow within 100 ms, with no click larger than the input.
   - The bounce must equal live playback. Bounces use the same code with `NoOfflineMode`, and the conformance suite's block-size invariance covers the rest.
   - Pinned in Task 11: `synced_time_follows_a_tempo_jump_with_a_glide`.
4. **A Multi-Q song opened, edited and saved where Multi-Q is missing (Windows).**
   - The slot must still be Multi-Q, with its state blob and overlay byte-identical.
   - The audio must pass dry.
   - Pinned in Task 9: `a_missing_multiq_slot_survives_edit_and_save`.
5. **The automation of a log-tapered parameter.**
   - A lane drawn at 0.5 on HPF Freq (10–2000 Hz) must reach the unit as √(10·2000) ≈ 141.4 Hz.
   - The lane's label must show "141 Hz".
   - Existing linear CLAP/VST3 automation must be bit-identical.
   - Pinned in Task 3 (`log_scale_midpoint_is_geometric_mean`, `linear_scale_matches_param_plain_bit_for_bit`) and Task 5 (`lane_text_uses_taper_and_unit`).

---

### Task 1: Licence notices for ported DSP code (and the Windows notices gap)

**Files:**
- Create:
  - `scripts/licence-texts/dsp-port-a/LICENSE`: the reference Rust DAW's `LICENSE-MIT` at `df036095`, byte for byte, from the scratchpad clone `…/scratchpad/refdaw/LICENSE-MIT`.
  - `scripts/licence-texts/dsp-port-a/SOURCE`: the lines `url=`, `commit=df036095…` (full hash from `git -C …/refdaw rev-parse HEAD`) and `path=LICENSE-MIT`.
  - `scripts/licence-texts/dsp-port-b/LICENSE`, `SOURCE`: the same, for the sister library at `46f9f8ef` (`…/scratchpad/reflibs`).
- Modify:
  - `scripts/third-party-notices.sh`: a section after "Interface controls".
  - `.github/workflows/ci.yml`:
    - the notices step greps `'^Ported DSP code '`;
    - the Windows job generates the notices before `windows-dist.sh`.
  - `scripts/windows-dist.sh`: copy `target/third-party/THIRD-PARTY.txt` to `licences/THIRD-PARTY.txt`, and list it in the README text.
  - `crates/vizdaw-app/src/licences.rs`: `bundled_folder`.
- Test: `crates/vizdaw-app/tests/licences.rs`

**Interfaces:**
- Produces:
  - `bundled_folder(exe: &Path, os: LicenceOs) -> Option<PathBuf>`, with `pub enum LicenceOs { Mac, Windows, Other }`. This replaces `mac: bool`; update its callers.
  - The two licence folders, which later tasks append `# ported:` lines to.

- [ ] **Step 1: Write the failing tests** (`crates/vizdaw-app/tests/licences.rs`)

```rust
#[test]
fn windows_licences_sit_beside_the_exe() {
    let p = bundled_folder(Path::new(r"C:\VizDAW\VizDAW.exe"), LicenceOs::Windows).unwrap();
    assert_eq!(p, Path::new(r"C:\VizDAW").join("licences"));
}
#[test]
fn mac_and_linux_folders_are_unchanged() {
    assert_eq!(bundled_folder(Path::new("/A/VizDAW.app/Contents/MacOS/VizDAW"), LicenceOs::Mac).unwrap(),
               Path::new("/A/VizDAW.app/Contents/Resources/Licences"));
    assert_eq!(bundled_folder(Path::new("/usr/bin/vizdaw"), LicenceOs::Other).unwrap(),
               Path::new("/usr/share/vizdaw/Licences"));
}
```

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p vizdaw-app --test licences`. Expected: a compile FAIL, because `LicenceOs` is not defined.

- [ ] **Step 3: Implement**
  - `bundled_folder`: implement as in the tests.
  - The notices section prints three header lines:
    - "Ported DSP code (crates/core-dsp: from the reference Rust DAW and its sister DSP library)"
    - "Licence: MIT"
    - "Source and changes: scripts/licence-texts/dsp-port-a/SOURCE, dsp-port-b/SOURCE"
  - Then it calls `texts(...)` on both `LICENSE` files through `need(...)`.
  - The script dies when either `SOURCE` lacks `url` or `commit` (`read_pins`).
  - CI's Windows job step:

    ```
    bash scripts/third-party-notices.sh --target x86_64-pc-windows-msvc target/third-party/THIRD-PARTY.txt
    ```

    It runs before "Lay out the download".

- [ ] **Step 4: Run the tests and the script**
  - Run: `cargo test -p vizdaw-app --test licences`. Expected: PASS.
  - Run:

    ```
    scripts/third-party-notices.sh /tmp/tp.txt && grep -c '^Ported DSP code ' /tmp/tp.txt
    ```

    Expected: `1`.
  - **[Windows CI]** The download contains `licences\THIRD-PARTY.txt`.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add scripts .github crates/vizdaw-app crates/vizdaw-gpui
git commit -m "chore(licences): notices for ported DSP code; Windows ships THIRD-PARTY.txt"
```

---

### Task 2: `core-dsp` foundation: types, registry, ported primitives, conformance suite

**Files:**
- Create:
  - `crates/core-dsp/Cargo.toml`:
    - `[dependencies]` stays empty;
    - features: `testing = []` and `test-units = []`;
    - dev-dependencies: `core-engine` (path, for `rt_check`), `proptest = "1"`, and `core-dsp` with both features.
  - `crates/core-dsp/src/lib.rs`: the lints, the re-exports, the `Effect` trait, `Transport`, `registry`, `descriptor` and `make`.
  - `crates/core-dsp/src/params.rs`: `Taper`, `Unit`, `ParamSpec`, `Preset`, `UnitDescriptor`, `Category` and `sanitize_param`.
  - `crates/core-dsp/src/dsp/mod.rs`, `biquad.rs` (ported, `f64`), `delay_line.rs` (ported), `ramp.rs`, `flush.rs` (ported).
  - `crates/core-dsp/src/units/mod.rs` and `units/test_gain.rs` (behind `test-units`).
  - `crates/core-dsp/src/testing.rs` (behind `testing`).
- Modify: the workspace `Cargo.toml`, which gains:

  ```toml
  [profile.dev.package.core-dsp]
  opt-level = 3
  ```

- Test:
  - `crates/core-dsp/tests/foundation.rs`
  - `crates/core-dsp/tests/conformance.rs`
  - `crates/core-dsp/tests/rt_alloc.rs`
  - `crates/core-dsp/tests/no_locks.rs`

**Interfaces:**
- Produces, in `core_dsp`:

```rust
pub enum Taper { Linear, Log }
pub enum Unit { None, Db, Hz, Ms, Seconds, Percent, Ratio }
pub enum Category { Eq, Dynamics, Reverb, Delay, Modulation, Distortion, Utility }
pub struct ParamSpec { pub id: u32, pub name: &'static str, pub module: &'static str, pub min: f64, pub max: f64,
    pub default: f64, pub taper: Taper, pub unit: Unit, pub choices: &'static [&'static str],
    pub automatable: bool, pub read_only: bool, pub affects_latency: bool }
pub struct Preset { pub name: &'static str, pub values: &'static [(u32, f64)] }
pub struct UnitDescriptor { pub id: &'static str, pub name: &'static str, pub category: Category,
    pub params: &'static [ParamSpec], pub presets: &'static [Preset], pub key_input: bool, pub state_version: u32 }
pub struct Transport { pub playing: bool, pub beats: f64, pub tempo_bpm: f64 }
pub trait Effect: Send {
    fn descriptor(&self) -> &'static UnitDescriptor;
    fn prepare(&mut self, sample_rate: f64, max_frames: usize);
    fn reset(&mut self);
    fn set_param(&mut self, index: usize, plain: f64);
    fn process(&mut self, left: &mut [f32], right: &mut [f32], key: Option<(&[f32], &[f32])>, transport: &Transport);
    fn latency(&self) -> u32;
    fn gain_reduction_db(&self) -> f32 { 0.0 }
}
pub fn registry() -> &'static [&'static UnitDescriptor];   // ordered by name
pub fn descriptor(id: &str) -> Option<&'static UnitDescriptor>;
pub fn make(id: &str) -> Option<Box<dyn Effect>>;
pub fn sanitize_param(spec: &ParamSpec, v: f64) -> f64;   // NaN→default, ±∞ and out of range clamp, choices round
pub fn preset_values(unit: &UnitDescriptor, preset: &Preset) -> Vec<(u32, f64)>;  // every non-read-only param, defaults filled
```

- Primitives in `core_dsp::dsp`:
  - `Biquad`, `Coeffs`, `FilterKind`: peak, low shelf, high shelf, HP, LP;
  - `butterworth_qs(order) -> &'static [f64]`;
  - `Coeffs::magnitude_db(freq, sr)`;
  - `DelayLine`, with a fixed length set in `new`, `write`, `read_frac_cubic` and `read_frac_linear`;
  - `Ramp`: `set_target(v, frames)`, `next() -> f32`, `is_settled()`, landing exactly on the target;
  - `flush(x: f64) -> f64` and `sanitize_sample(x: f32) -> f32`.
- The `test-gain` unit (only with `test-units`):
  - name "Test Gain";
  - `key_input: true`;
  - params:
    - 1 Gain: −60…24 dB, default 0, linear;
    - 2 Freq: 20…20 000 Hz, Log, default 1000, no audible effect;
    - 3 Mode: A/B/C;
    - 4 Latency: "0"/"64", `affects_latency`, not automatable;
    - 5 Gain Reduction: read-only, −40…0.
  - When a key is passed, the output is the key. Otherwise it is the input × the gain.
  - `latency()` is 0 or 64.
  - Presets: Unity, and Minus Six (Gain −6).
- `core_dsp::testing`:

```rust
pub fn impulse(len: usize, at: usize) -> Vec<f32>;
pub fn sine(freq: f64, sr: f64, len: usize, peak_db: f64) -> Vec<f32>;
pub fn noise(seed: u64, len: usize) -> Vec<f32>;            // xorshift, ±0.5
pub fn goertzel_db(buf: &[f32], freq: f64, sr: f64) -> f64;
pub fn peak_db(buf: &[f32]) -> f64;
pub fn prepared(id: &str, sr: f64) -> Box<dyn Effect>;      // make + prepare(sr, 4096) + reset
pub struct Event { pub frame: usize, pub index: usize, pub value: f64 }
pub fn render(fx: &mut dyn Effect, l: &[f32], r: &[f32], key: Option<(&[f32], &[f32])>,
              block: usize, events: &[Event], t: &Transport) -> (Vec<f32>, Vec<f32>); // splits at event frames
pub fn normal_or_zero(x: f32) -> bool;
```

- [ ] **Step 1: Write the failing tests**
  - `foundation.rs`:

```rust
#[test] fn sanitize_param_maps_nan_to_default_and_clamps() { /* NaN→default, +inf→max, -1e9→min, choice 1.6→2.0 */ }
#[test] fn biquad_peak_reads_its_gain_at_centre() { /* +6 dB peak at 1 kHz, Q 1, 48 kHz: magnitude_db(1000) == 6.0 ± 0.05, and a rendered sine at 1 kHz gains 6.0 ± 0.1 dB */ }
#[test] fn butterworth_hp_12db_is_3db_down_at_fc() { /* 100 Hz HP order 2: −3.0 ± 0.2 at 100 Hz, ≤ −23 at 25 Hz */ }
#[test] fn ramp_lands_exactly_on_target() { /* 0→-12 dB as gain over 960 frames: frame 959 == target exactly, monotone */ }
#[test] fn cubic_read_of_an_integer_delay_is_exact() { /* read_frac_cubic(100.0) == sample written 100 frames ago, bit-exact */ }
```

  - `conformance.rs`: every test loops `for d in registry()`, and the failure message names `d.id`.

```rust
#[test] fn ids_ascend_from_one_without_gaps_and_names_are_unique() {}
#[test] fn defaults_are_in_range_and_choice_ranges_match_their_texts() {} // choices ⇒ min 0, max len−1, stepped
#[test] fn read_only_and_latency_params_are_never_automatable() {}
#[test] fn presets_are_in_range_unique_and_known() {}       // every (id, v) names a param, v within range, names unique per unit, 1..=8 presets
#[test] fn hostile_param_values_give_finite_output() {}      // every param set to NaN, +inf, -inf, 1e300 in turn; 1 s of noise; all outputs finite
#[test] fn nan_and_inf_input_never_reach_the_output() {}     // block of NaN/inf in input and key; next 1 s finite and normal_or_zero
#[test] fn silence_after_an_impulse_is_never_subnormal() {}  // impulse then 10 s zeros at 48 kHz; every sample normal_or_zero
#[test] fn output_is_identical_for_every_block_size() {}     // 3 s noise(7) at 48 kHz, events: first automatable continuous param → max at 4800, → default at 52_000; blocks [1,17,64,480,4096] bit-identical
#[test] fn random_settings_never_blow_up() {}                // proptest, 64 cases: random automatable values, events, block 1..=4096; finite, peak ≤ 15.85 (+24 dBFS)
```

  - `rt_alloc.rs`:
    - It uses `#[global_allocator] static A: core_engine::rt_check::CountingAlloc`.
    - `no_effect_allocates_while_processing`: for every unit, prepare and reset, then `rt_check::arm()`. Then 200 blocks of 512 frames with events on every automatable param, and a key when `key_input`. Then `disarm()` and `assert_eq!(rt_check::count(), 0)`.
  - `no_locks.rs`:
    - `core_dsp_source_takes_no_locks` scans `src/**/*.rs`.
    - It fails on `Mutex`, `RwLock`, `Condvar`, `mpsc`, `thread::sleep`, `println!`, `eprintln!`, `Vec::new`, `vec!`, `Box::new` or `.push(` inside any `fn process`, `fn set_param` or `fn reset` body. To find a body, count braces from the `fn` line.

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-dsp --test foundation`. Expected: a compile FAIL, because the crate is empty.

- [ ] **Step 3: Implement**
  - The types are as listed. `test-gain` exists only with `test-units`. `registry()` sorts by `name`.
  - **Ports** from the reference Rust DAW:
    - `biquad.rs`: RBJ cookbook, TDF-II. Move it to `f64`.
    - `util.rs` `DelayLine` / `flush`. Add the cubic Hermite read.
  - Append the `# ported:` lines to `dsp-port-a/SOURCE`.

- [ ] **Step 4: Run the tests to see them pass**
  - Run each in turn: `cargo test -p core-dsp --test foundation`, `--test conformance`, `--test rt_alloc`, `--test no_locks`.
  - Expected: PASS. The conformance tests run over `test-gain` only so far.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-dsp --all-targets --all-features -- -D warnings
git add Cargo.toml Cargo.lock crates/core-dsp scripts/licence-texts
git commit -m "feat(dsp): core-dsp crate: parameter tables, registry, ported primitives, conformance suite"
```

---

### Task 3: Model: `PluginFormat::Builtin`, format v17, tapers, units and value text

Precondition: `plugin-suite` has been rebased onto `origin/next`, which already contains `midi-regions` (v16).

**Files:**
- Modify:
  - `crates/core-model/src/mixer.rs` (`PluginFormat`)
  - `crates/core-model/src/file.rs` (`VERSION`, `MIGRATIONS`, `migrate_v16_to_v17`, the doc comment's version)
  - `crates/core-model/src/automation.rs`
  - `fixtures/demo.vizdaw/project.json` (regenerated)
  - Every exhaustive `match` on `PluginFormat` the compiler finds in `core-model`
- Test:
  - `crates/core-model/tests/file_v17.rs`
  - `crates/core-model/tests/automation.rs`
  - Update the version assertions in `tests/mixer_document.rs`, `tests/learn.rs` and `core-ffi/tests/persistence.rs`

**Interfaces:**
- Produces, in `core_model::mixer`: `PluginFormat::Builtin`, serialised `"builtin"`.
- Produces, in `core_model::automation`:

```rust
pub enum ParamTaper { #[default] Linear, Log }          // Copy, Eq, serde snake_case
pub enum ParamUnit { #[default] None, Db, Hz, Ms, Seconds, Percent, Ratio }
pub struct ParamScale { pub min: f64, pub max: f64, pub stepped: bool, pub taper: ParamTaper }
impl ParamScale {
    pub fn plain(&self, normalised: f64) -> f64;      // Linear: == param_plain(...) bit for bit; Log: min·(max/min)^n (min<=0 → linear); stepped rounds
    pub fn normalised(&self, plain: f64) -> f64;      // inverse, clamped 0..=1, NaN → 0
}
pub fn param_text(plain: f64, unit: ParamUnit, choices: &[String], stepped: bool) -> String; // spec §10 rules, exactly
```

- [ ] **Step 1: Write the failing tests**
  - `file_v17.rs`:

```rust
#[test] fn a_v16_song_opens_and_saves_as_v17_unchanged() { /* load a v16 fixture JSON, save, version == 17, document equal */ }
#[test] fn a_builtin_slot_round_trips() { /* PluginRef{format:Builtin,id:"reverb",name:"Reverb",vendor:"VizDAW",version:"1"} with overlay [[2,100.0]] saves as "format":"builtin" and loads equal */ }
#[test] fn an_unknown_builtin_id_loads() { /* id "tape-echo" loads without error; model does not validate unit ids */ }
#[test] fn a_v18_song_is_refused_as_newer() { /* NewerFormat */ }
```

  - `automation.rs` (add):

```rust
#[test] fn linear_scale_matches_param_plain_bit_for_bit() { /* 1000 values in 0..=1, several ranges, stepped and not: to_bits equal */ }
#[test] fn log_scale_midpoint_is_geometric_mean() { /* 10..2000 Log: plain(0.5) == (10.0f64*2000.0).sqrt() ± 1e-9; normalised(plain(x)) == x ± 1e-12 */ }
#[test] fn log_scale_with_nonpositive_min_falls_back_to_linear() {}
#[test] fn param_text_follows_the_spec() {
    assert_eq!(param_text(-6.0, ParamUnit::Db, &[], false), "-6.0 dB");
    assert_eq!(param_text(141.42, ParamUnit::Hz, &[], false), "141 Hz");
    assert_eq!(param_text(1200.0, ParamUnit::Hz, &[], false), "1.20 kHz");
    assert_eq!(param_text(18000.0, ParamUnit::Hz, &[], false), "18.0 kHz");
    assert_eq!(param_text(2.5, ParamUnit::Ms, &[], false), "2.50 ms");
    assert_eq!(param_text(37.5, ParamUnit::Ms, &[], false), "37.5 ms");
    assert_eq!(param_text(375.0, ParamUnit::Ms, &[], false), "375 ms");
    assert_eq!(param_text(1.5, ParamUnit::Seconds, &[], false), "1.50 s");
    assert_eq!(param_text(30.0, ParamUnit::Percent, &[], false), "30%");
    assert_eq!(param_text(4.0, ParamUnit::Ratio, &[], false), "4.0:1");
    let c = vec!["Room".to_string(), "Hall".into(), "Plate".into()];
    assert_eq!(param_text(1.4, ParamUnit::None, &c, true), "Hall");
    assert_eq!(param_text(9.0, ParamUnit::None, &c, true), "Plate");
    assert_eq!(param_text(0.123, ParamUnit::None, &[], false), "0.12");
}
```

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-model --test file_v17`. Expected: FAIL.

- [ ] **Step 3: Implement**
  - Implement as listed. The migration is the identity, with a doc comment in the house style.
  - Regenerate the fixture: `cargo run -p vizdaw-play -- --write-demo`.

- [ ] **Step 4: Run the tests to see them pass**
  - Run: `cargo test -p core-model --test file_v17`, then `--test automation`, then `--test mixer_document`, then `--test learn`. Expected: PASS.
  - Run:

    ```
    cargo run -p vizdaw-play -- fixtures/demo.vizdaw --seq Song --offline /tmp/demo.txt && diff fixtures/demo.offline.txt /tmp/demo.txt
    ```

    Expected: no difference.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-model --all-targets -- -D warnings
git add crates/core-model crates/core-ffi/tests/persistence.rs fixtures
git commit -m "feat(model): Builtin plug-in format, song format v17, parameter tapers and value text"
```

---

### Task 4: Host: `BuiltinFormat`, instance, processor, mirror, presets, state, restart, `sidechain_routed`

**Files:**
- Create:
  - `crates/core-host/src/builtin/mod.rs`: `BuiltinFormat`, `builtin_ref`, `builtin_info` and `preset_values`.
  - `crates/core-host/src/builtin/instance.rs`
  - `crates/core-host/src/builtin/processor.rs`
  - `crates/core-host/src/builtin/state.rs`
- Modify:
  - `crates/core-host/Cargo.toml`: `core-dsp` as a dependency; `core-dsp` with `features = ["test-units"]` as a dev-dependency.
  - `crates/core-host/src/lib.rs`
  - `crates/core-host/src/host.rs`: in `PluginHost::new`, `formats` gains `Box::new(BuiltinFormat)`.
  - `crates/core-host/src/info.rs`: `ParamInfo` gains `taper`, `unit` and `choices`, all `#[serde(default, skip_serializing_if = …)]`.
  - `crates/core-host/src/process.rs`: `ProcessCtx.sidechain_routed: bool`.
  - `crates/core-host/src/adapt.rs`:
    - `ParamRange` gains a `ParamScale`;
    - `Core::automate` uses `scale.plain`;
    - `PluginEffect::process_block` sets `sidechain_routed: sidechain.is_some()`;
    - `PluginSynth` sets `false`.
  - The other nine `ProcessCtx` literals, which set `sidechain_routed: false`:
    - `vizdaw-scan/src/main.rs`;
    - the `core-host/tests/` files;
    - `core-ffi/tests/multiq_render.rs`;
    - `platform-macos/tests/au.rs` **[macOS CI]**.
- Test:
  - `crates/core-host/tests/builtin.rs`
  - `crates/core-host/tests/rt_alloc_builtins.rs`
  - `crates/core-host/tests/catalog.rs` (the serde check)

**Interfaces:**
- Consumes:
  - from Task 2: `core_dsp::{make, descriptor, registry, preset_values, Effect, Transport}`;
  - from Task 3: `ParamScale`, `ParamTaper`, `ParamUnit`, `PluginFormat::Builtin`.
- Produces, in `core_host::builtin`:

```rust
pub const BUILTIN_VENDOR: &str = "VizDAW";
pub struct BuiltinFormat;                                     // impl PluginFormat
pub fn builtin_ref(id: &str) -> Option<PluginRef>;            // format Builtin, name from descriptor, vendor, version = state_version
pub fn builtin_info(id: &str) -> Option<PluginInfo>;          // kind Effect; inputs [Main stereo, (+ Sidechain stereo if key_input)]; outputs [Main stereo]; params mapped; latency at defaults
pub fn preset_values(id: &str, preset: &str) -> Option<Vec<(ParamId, f64)>>;
pub fn preset_names(id: &str) -> Vec<String>;
```

- Unknown ID: `finish` fails with `HostError::LoadFailed(format!("{name} is not in this version of VizDAW"))`.
- State blob: `{"unit":…, "version":1, "params":[[id, v], …]}`.
- Restart: `idle()` reports `restart: true, latency_changed: true` while the mirror's `wanted_latency != info().latency`.

- [ ] **Step 1: Write the failing tests** (`builtin.rs`)

  Use `test-gain` through a `PluginHost` and the shelf factory, as `engine_plugins.rs` does.

```rust
#[test] fn every_registered_unit_has_a_ref_and_info() { /* builtin_ref/info for each core_dsp::registry() id; sidechain port iff key_input; ParamInfo taper/unit/choices copied */ }
#[test] fn an_unknown_unit_is_a_placeholder_with_its_reason() { /* slot id "nope": host.failure(slot) contains "not in this version of VizDAW"; audio passes */ }
#[test] fn automation_splits_the_block_at_each_change() { /* test-gain, events at frames 100 and 300 of a 512 block (gain −60 then 0 dB): samples 0..99 unity, 100..~ ramping down, 300.. ramping up — gain at frame 99 == 1.0 exactly */ }
#[test] fn state_round_trip_restores_every_value_and_latency() { /* set Gain −6, Mode C, Latency "64"; save_state; fresh instance load_state; param_value equal; info().latency == 64 after first activate */ }
#[test] fn state_of_another_unit_is_rejected() { /* load "unit":"reverb" blob into test-gain → StateRejected */ }
#[test] fn state_with_hostile_values_loads_clamped() { /* NaN → default, 1e9 → max, unknown id 99 ignored */ }
#[test] fn changing_a_latency_param_restarts_with_new_latency() { /* active test-gain, set Latency "64" via the host's set_param; after a block, idle() reports restart; after reactivation info().latency == 64 */ }
#[test] fn unrouted_key_never_reaches_the_effect() { /* PluginEffect with sidechain None and a loud zero-filled port: output == input×gain; with Some(key): output == key */ }
#[test] fn surface_preset_load_applies_in_the_processor() { /* instance.load_preset(1) ("Minus Six") → next block's output is −6 dB; presets().current == Some(1) */ }
#[test] fn gain_reduction_reads_back_through_param_value() { /* read-only param 5 reflects mirror */ }
```

  - `rt_alloc_builtins.rs`:
    - `builtins_render_without_allocating` follows `rt_alloc_plugins.rs`.
    - It inserts every registered unit, and `test-gain` with a sidechain from another strip.
    - It automates every automatable param through `Engine` automation.
    - It loads a preset mid-run through `load_preset`.
    - Expected: `rt_check::count() == 0`.
  - `catalog.rs`: `catalog_json_of_a_clap_entry_is_unchanged` serialises a `ParamInfo` with the default taper, unit and choices. Its JSON must have no `taper`, `unit` or `choices` key.

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-host --test builtin`. Expected: FAIL.

- [ ] **Step 3: Implement as listed**
  - The processor walks `ctx.params_in`. At each distinct frame it:
    1. processes up to that frame;
    2. applies every change at that frame, through `sanitize_param` and `set_param(index)`;
    3. writes the mirror values.
  - It passes `key = Some(…)` only when `ctx.sidechain_routed && key_input`.
  - After processing it stores `gain_reduction_db()`.
  - The pending preset is applied at frame 0 of the next block.

- [ ] **Step 4: Run the tests to see them pass**
  - Run, in turn:
    - `cargo test -p core-host --test builtin`
    - `cargo test -p core-host --test rt_alloc_builtins`
    - `cargo test -p core-host --test catalog`
    - `cargo test -p core-host --test rt_alloc_plugins`
    - `cargo test -p core-host --test engine_plugins`
  - Expected: PASS.
  - **[macOS CI]** `platform-macos` tests compile.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-host -p vizdaw-scan --all-targets -- -D warnings
git add crates/core-host crates/vizdaw-scan crates/core-ffi/tests/multiq_render.rs crates/platform-macos/tests/au.rs Cargo.lock
git commit -m "feat(host): built-in plug-in format with sample-accurate automation, presets, state and key routing"
```

---

### Task 5: Catalogue, FFI rows, tapers everywhere, the Built-in browser folder, DAWproject export

**Files:**
- Modify:
  - `crates/core-host/src/catalog.rs`:
    - `browser(kind)` puts the built-in rows first, for `Effect`;
    - `rows()` is unchanged.
  - `crates/core-ffi/src/snapshot.rs`:
    - `PluginFormatTag::Builtin`, with both `From` impls;
    - `ParamRow` gains `taper: ParamTaperTag`, `unit: ParamUnitTag`, `choices: Vec<String>` and `text: String`, all `#[uniffi(default)]`.
  - `crates/core-ffi/src/catalog.rs`: the row path `builtin:<id>`. `set_plugin_formats_off` ignores `Builtin`.
  - `crates/core-ffi/src/session.rs`: replace the five `param_plain` calls with `ParamScale::plain`.
  - `crates/core-ffi/src/creative.rs`, `crates/core-ffi/src/automation.rs`: the inverse mapping uses `ParamScale::normalised`.
  - `crates/vizdaw-app/src/plugins.rs`: `format_folder(Builtin) == "Built-in"`, and that folder sorts first.
  - `crates/vizdaw-app/src/plugin_window.rs`:
    - `value_text` uses `param_text`;
    - `normalised` and its inverse use `ParamScale`.
  - `crates/vizdaw-app/src/strip_chart/lane.rs`: the lane label uses `ParamScale` and `param_text`.
  - `crates/vizdaw-app/src/plugin_browser.rs`
  - `crates/core-io/src/dawproject/export.rs`: a built-in slot is left out with the report line `"Built-in effect on track '<name>': <unit name> (not in DAWproject)"`, under a new constant `BUILTIN_LEFT_OUT = "VizDAW built-in effects"`.
  - The other exhaustive matches the compiler finds:
    - `core-io/src/dawproject/plugins.rs`, `import.rs`, `record.rs`;
    - `core-ffi/src/co_producer_branches.rs`, `mixer_chores.rs` (temporary arms, filled in Task 7);
    - `vizdaw-play/src/plugins.rs`;
    - `core-host/src/scan.rs`.
- Test:
  - `crates/core-host/tests/catalog.rs`
  - `crates/core-ffi/tests/catalog.rs`
  - `crates/core-ffi/tests/params.rs`
  - `crates/vizdaw-app/tests/plugin_window.rs`
  - `crates/vizdaw-app/tests/plugin_browser.rs`
  - `crates/vizdaw-app/tests/strip_lane.rs`
  - `crates/core-io/tests/dawproject_export.rs`

**Interfaces:**
- Consumes: Tasks 3 and 4.
- Produces:
  - `ParamTaperTag { Linear, Log }`;
  - `ParamUnitTag { None, Db, Hz, Ms, Seconds, Percent, Ratio }`;
  - `ParamRow.text`, the current value's `param_text`;
  - `PluginFormatTag::Builtin`.

- [ ] **Step 1: Write the failing tests**

```rust
// core-host/tests/catalog.rs
#[test] fn browser_lists_builtins_first_and_never_scans_them() { /* empty catalog: browser(Effect) starts with the registry's units, path "builtin:<id>", status Ok; rows() is empty; browser(Instrument) has none */ }
#[test] fn formats_off_never_hides_builtins() {}
// core-ffi/tests/params.rs
#[test] fn param_rows_carry_taper_unit_choices_and_text() { /* a running test-gain slot: Freq row taper Log unit Hz text "1.00 kHz"; Mode row choices ["A","B","C"] */ }
#[test] fn typed_value_on_a_log_param_reaches_the_plugin_plain() {}
// vizdaw-app/tests/plugin_window.rs
#[test] fn slider_position_of_a_log_param_is_geometric() { /* 10..2000 Log at 141.42 → normalised 0.5 ± 1e-6 */ }
#[test] fn value_text_shows_units_and_choice_names() {}
// vizdaw-app/tests/strip_lane.rs
#[test] fn lane_text_uses_taper_and_unit() { /* lane value 0.5 on HPF Freq (10..2000 Log Hz) labels "141 Hz" */ }
// vizdaw-app/tests/plugin_browser.rs
#[test] fn the_builtin_folder_comes_first_with_maker_vizdaw() {}
// core-io/tests/dawproject_export.rs
#[test] fn builtin_slots_are_left_out_of_dawproject_with_a_line() {}
```

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-host --test catalog browser_lists`. Expected: FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run the tests to see them pass**
  - Run, in turn:
    - `cargo test -p core-host --test catalog`
    - `cargo test -p core-ffi --test catalog`
    - `cargo test -p core-ffi --test params`
    - `cargo test -p core-ffi --test automation`
    - `cargo test -p core-ffi --test creative`
    - `cargo test -p vizdaw-app --test plugin_window`
    - `cargo test -p vizdaw-app --test plugin_browser`
    - `cargo test -p vizdaw-app --test strip_lane`
    - `cargo test -p core-io --test dawproject_export`
  - Expected: PASS. Every existing test in those files must still pass, because linear behaviour is unchanged.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-host -p core-ffi -p core-io -p vizdaw-app -p vizdaw-play --all-targets -- -D warnings
git add crates
git commit -m "feat(plugins): built-in rows in the browser, tapered sliders and lanes, units in value text"
```

---

### Task 6: The plug-in window: choice menus, read-only rows, the Preset pop-up, `mixer.load_preset`

**Files:**
- Modify:
  - `crates/core-control/src/registry.rs`:
    - `mixer.load_preset`: `MIXER_LOAD_PRESET_PARAMS` is `slot` (number, required) and `preset` (text, required, help "A preset name, as plugin_params lists it.");
    - class `Change`;
    - `key_only(cmd("mixer.load_preset", "Mixer", "Load Preset", None, true))`;
    - `MIXER_IDS` gains it.
  - `crates/core-control/src/co_producer.rs`: `TRANSLATED` gains `mixer.load_preset`.
  - `crates/core-ffi/src/mixer_chores.rs`: in `commands_for`, a `"mixer.load_preset"` arm builds one `MixerCmd::SetPluginParams { slot, params: preset_values(..) }`. It refuses:
    - a non-built-in slot: "Presets of that plug-in are not available here.";
    - an unknown preset: "‹Unit› has no preset ‹name›.".
  - `crates/core-ffi/src/translate.rs`
  - `crates/vizdaw-app/src/mixer/commands.rs`
  - `crates/vizdaw-app/src/plugin_window.rs`: the model gains `presets: Vec<String>`, `current_preset: Option<usize>`, `choice_rows` and `read_only_rows`.
  - `crates/vizdaw-gpui/src/plugin_windows/view.rs`:
    - the header Preset pop-up, for built-in slots only;
    - a choice row is a pop-up menu of `choices`;
    - a read-only row is a level bar from `min` to `max` plus the text.
- Test:
  - `crates/core-ffi/tests/mixer_chores.rs`
  - `crates/core-control/tests/commands.rs`
  - `crates/core-control/tests/co_producer.rs` (ledger)
  - `crates/vizdaw-app/tests/plugin_window.rs`
  - `crates/vizdaw-gpui/tests/plugin_window_view.rs`

**Interfaces:**
- Consumes: from Task 4, `core_host::builtin::{preset_values, preset_names}`.
- Produces: the command `mixer.load_preset {slot, preset}`, whose undo label is "Load Preset". It is used by the window, by the Co-Producer (Task 7) and by `vizctl`.
- Preset names match ignoring ASCII case, with `-` accepted for `−` (U+2212). So "master -1 dbtp" finds "Master −1 dBTP".

- [ ] **Step 1: Write the failing tests**

```rust
// core-ffi/tests/mixer_chores.rs
#[test] fn load_preset_is_one_step_with_every_value() { /* test-gain slot, preset "Minus Six": one SetPluginParams with all non-read-only params (Gain −6, others default); undo restores previous overlay */ }
#[test] fn load_preset_refuses_hostile_input() { /* unknown slot, a CLAP slot, unknown preset "Nope", 600-char name: Model error, document unchanged */ }
// vizdaw-app/tests/plugin_window.rs
#[test] fn builtin_window_offers_presets_and_choice_rows() { /* presets == ["Unity","Minus Six"]; Mode row is a choice row with ["A","B","C"]; GR row is read-only */ }
#[test] fn picking_a_preset_runs_load_preset() { /* the model's pick returns the command id "mixer.load_preset" with slot and preset */ }
// vizdaw-gpui/tests/plugin_window_view.rs
#[test] fn the_header_shows_a_preset_menu_for_builtins_only() {}
#[test] fn a_choice_row_is_a_menu_and_each_pick_is_one_undo_step() {}
```

  - Ledger: bump `COMMANDS.len()`, the `CHANGE` list, `MIXER_IDS.len()` and `PREVIEWABLE.len()` by 1, with the reason "plugin-suite Task 6 adds mixer.load_preset".

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-ffi --test mixer_chores load_preset`. Expected: FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run the tests to see them pass**
  - Run, in turn:
    - `cargo test -p core-control --test commands`
    - `cargo test -p core-control --test co_producer`
    - `cargo test -p core-ffi --test mixer_chores`
    - `cargo test -p vizdaw-app --test plugin_window`
    - `cargo test -p vizdaw-gpui --test plugin_window_view`
    - `cargo test -p vizdaw-gpui --test plugin_windows`
    - `cargo test -p vizdaw-gpui --test settings_keys` (the command is listed and bindable)
  - Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi -p vizdaw-app -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(plugin-window): choice menus, gain-reduction rows and presets for built-ins; mixer.load_preset"
```

---

### Task 7: Co-Producer plumbing: `builtin:` references, categories, parameter read-back with presets

**Files:**
- Modify:
  - `crates/core-control/src/registry.rs`:
    - `plugin_ref` accepts `builtin:<rest>`;
    - the help texts of `mixer.add_insert`, `set_eq`, `replace_insert` and `plugins.default_eq` name `builtin:<id>`;
    - the refusal text lists `builtin:<id>`.
  - `crates/core-ffi/src/mixer_chores.rs`:
    - `resolve_plugin`;
    - `plugin_ref_text` (`Builtin` → `builtin:<id>`);
    - `CoProducerPluginRow.category: String` (`#[uniffi(default)]`);
    - `plugins()` lists the built-ins first.
  - `crates/core-ffi/src/session/co_producer_mixer.rs`: `CoProducerParamsRow.presets: Vec<String>` (`#[uniffi(default)]`).
  - `crates/vizdaw-mcp/src/tools.rs`:
    - the `list_plugins` and `plugin_params` descriptions name `builtin:` and the presets;
    - a `mixer_load_preset` tool, or the existing mixer-tool table entry: follow how `mixer.set_param` is exposed.
  - `crates/core-ffi/src/co_producer_fixture.rs`
- Test:
  - `crates/core-control/tests/co_producer.rs`
  - `crates/core-ffi/tests/mixer_chores.rs`
  - `crates/vizdaw-mcp/tests/server.rs`
  - `crates/vizdaw-gpui/tests/co_producer_parity.rs`

**Interfaces:**
- Consumes: Tasks 4 and 6.
- Produces:
  - Co-Producer references `builtin:<id>`, effects only.
  - The category words: `eq`, `dynamics`, `reverb`, `delay`, `modulation`, `distortion`, `utility`; `""` for the catalogue.

- [ ] **Step 1: Write the failing tests**

```rust
// core-control/tests/co_producer.rs
#[test] fn plugin_ref_accepts_builtin_references() { /* "builtin:reverb" ok, "builtin:" refused, effect-only message lists builtin:<id> */ }
// core-ffi/tests/mixer_chores.rs
#[test] fn builtin_references_resolve_and_refuse() { /* builtin:test-gain resolves to Builtin ref; builtin:nope → "No built-in effect is builtin:nope."; as instrument → "Test Gain is an effect, not an instrument."; builtin:synth → refused */ }
#[test] fn list_plugins_puts_builtins_first_with_categories() { /* first rows format "built_in", status "ok", usable, category non-empty; catalogue rows category "" */ }
#[test] fn plugin_params_list_presets_for_builtins() { /* running test-gain: presets ["Unity","Minus Six"], rows carry text and choices; a CLAP slot: presets empty */ }
#[test] fn add_insert_builtin_preview_equals_apply() {}
// vizdaw-gpui/tests/co_producer_parity.rs: parity cases for mixer.add_insert builtin:test-gain and mixer.load_preset
// vizdaw-mcp/tests/server.rs
#[test] fn list_plugins_tool_text_names_builtins() {}
```

- [ ] **Step 2: Run the tests to see them fail**

  Run: `cargo test -p core-ffi --test mixer_chores builtin_references`. Expected: FAIL.

- [ ] **Step 3: Implement as listed**

- [ ] **Step 4: Run the tests to see them pass**
  - Run, in turn:
    - `cargo test -p core-control --test co_producer`
    - `cargo test -p core-control --test names`
    - `cargo test -p core-ffi --test mixer_chores`
    - `cargo test -p core-ffi --test co_producer`
    - `cargo test -p vizdaw-mcp --test server`
    - `cargo test -p vizdaw-gpui --test co_producer_parity`
  - Expected: PASS.

- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-control -p core-ffi -p vizdaw-mcp -p vizdaw-gpui --all-targets -- -D warnings
git add crates
git commit -m "feat(co-producer): builtin references, plug-in categories and preset read-back"
```

---

### Unit tasks (8, 10–17): common shape

Each unit task:

- **Creates:**
  - `crates/core-dsp/src/units/<unit>.rs`: a `pub static DESCRIPTOR: UnitDescriptor` with spec §11's table, presets and category, plus the effect struct;
  - `crates/core-dsp/tests/<unit>.rs`.
- **Modifies:**
  - `crates/core-dsp/src/units/mod.rs`, so `registry()` and `make()` include the unit;
  - the `dsp-port-*/SOURCE` `# ported:` lines.
- **Gets these for free from registration:** the conformance suite (Task 2), `rt_alloc.rs`, and the host's `rt_alloc_builtins` (Task 4).
- **Runs:** `cargo test -p core-dsp --test <unit>`, then `--test conformance`, then `--test rt_alloc`, then `cargo test -p core-host --test rt_alloc_builtins`.
- **Lints and commits:**

```bash
cargo fmt --check && cargo clippy -p core-dsp --all-targets --all-features -- -D warnings
```

  The commit is `feat(dsp): <unit>`.
- **Co-Producer recipe changes** list their own test in `vizdaw-mcp/tests/server.rs`, and also run `cargo test -p vizdaw-mcp --test server`.

All levels below are at 48 kHz unless stated.

---

### Task 8: Channel EQ unit

**Files:**
- Create: `crates/core-dsp/src/units/channel_eq.rs`, which ports the reference's 7-band EQ.
- Test: `crates/core-dsp/tests/channel_eq.rs`

**Interfaces:** unit `channel-eq`, category `Eq`, 23 params (spec §11.1), 7 presets, latency 0.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn defaults_are_a_bit_exact_null() { /* 2 s noise(3): output.to_bits() == input.to_bits() */ }
#[test] fn mid_band_peak_reads_its_gain() { /* MF +6 dB at 1 kHz Q 1: sine 1 kHz gains 6.0 ± 0.1 dB; at 100 Hz 0.0 ± 0.1 */ }
#[test] fn hpf_slopes_meet_their_orders() { /* HPF on 100 Hz: 12 dB/oct → −3.0 ± 0.2 at 100, ≤ −23 at 25; 24 dB/oct → ≤ −47 at 25 */ }
#[test] fn shelves_reach_their_gain_far_from_the_corner() { /* LF +4 dB at 100 Hz: 20 Hz reads 4.0 ± 0.2 */ }
#[test] fn in_and_out_gain_are_exact() { /* Input +6, Output −6 on a sine: unity ± 1e-6 */ }
#[test] fn frequencies_above_nyquist_are_clamped() { /* 44.1 kHz with HMF at 20 kHz +12: finite, no blow-up */ }
#[test] fn sweeping_a_frequency_has_no_zipper() { /* MF freq automated 100→8000 over 1 s on a 440 Hz sine: max |y[n]−y[n−1]| ≤ 0.1 */ }
```

- [ ] **Step 2: Run** `cargo test -p core-dsp --test channel_eq`. Expected: FAIL.
- [ ] **Step 3: Implement**
  - Port `plugins/eq.rs` from the reference to `f64` biquads.
  - Apply the skip rules of spec §11.1.
  - Use the 16-frame coefficient updates while ramping.
- [ ] **Step 4: Run** the common set. Expected: PASS.
- [ ] **Step 5: Lint and commit** (common).

---

### Task 9: Channel EQ as the default EQ everywhere; Multi-Q as an extra

**Files:**
- Modify:
  - `crates/core-ffi/src/bundled.rs`:
    - `Resolved::Unset` and `Fallback` resolve to `channel_eq()`;
    - the fallback note is "‹name› is not available, so new channels get Channel EQ.";
    - `bundled_eq_name` no longer gates the switch.
  - `crates/vizdaw-app/src/plugin_prefs.rs`:
    - `eq_choices` includes Multi-Q when usable;
    - `default_eq_name()` with no choice is "Channel EQ";
    - a damaged stored choice is Channel EQ.
  - `crates/vizdaw-gpui/src/settings_window/plugins.rs`: menu items and text.
  - `crates/core-control/src/registry.rs`: the help of `plugins.default_eq` is "builtin:channel-eq, multi-q, or clap:…/au:…/vst3:… of an installed effect".
  - `crates/vizdaw-gpui/src/control/files.rs`: `builtin:channel-eq` answers at once, like `multi-q`.
  - `crates/core-ffi/src/starter.rs`: `is_multiq` becomes `is_default_eq`. The line texts become "its Channel EQ is in its place" and "Channel EQ is in its place".
  - `crates/vizdaw-mcp/src/recipes.rs`: `mix_drums` names `builtin:channel-eq` for the EQ.
- Test:
  - `crates/core-ffi/tests/default_eq.rs`
  - `crates/core-ffi/tests/new_channel_eq.rs`
  - `crates/core-ffi/tests/starter.rs`
  - `crates/core-ffi/tests/plugins.rs`
  - `crates/vizdaw-app/tests/plugin_prefs.rs`
  - `crates/vizdaw-gpui/tests/settings_plugins.rs`
  - `crates/vizdaw-mcp/tests/server.rs`

**Interfaces:**
- Consumes: `builtin_ref("channel-eq")`.
- Produces: `core_ffi::bundled::channel_eq() -> PluginRef`.
- `new_strip_eq()` gives:
  - `None` while the switch is off;
  - the chosen EQ when it is usable;
  - Channel EQ otherwise.

- [ ] **Step 1: Write the failing tests**

```rust
// core-ffi/tests/default_eq.rs
#[test] fn no_choice_means_channel_eq_on_every_system() { /* debug_set_multiq(None) (as on Windows) and Some(..): new_strip_eq() == channel_eq() both times */ }
#[test] fn an_unusable_choice_falls_back_to_channel_eq_with_its_note() {}
#[test] fn multiq_is_an_ordinary_choice_where_usable() { /* choose multi-q with debug_set_multiq(Some): new_strip_eq() == Multi-Q ref */ }
// core-ffi/tests/plugins.rs
#[test] fn a_missing_multiq_slot_survives_edit_and_save() { /* song with Multi-Q EQ slot + state blob + overlay; debug_set_multiq(None), no catalogue entry: slot is a placeholder, audio passes dry (output == input), a fader edit + save leaves the slot's PluginRef, state blob bytes and overlay identical */ }
// core-ffi/tests/starter.rs
#[test] fn channel_eq_stands_in_for_an_unusable_effect() {}
// vizdaw-app/tests/plugin_prefs.rs
#[test] fn eq_menu_lists_channel_eq_first_then_multiq_then_installed() {}
```

  Expectations in existing tests that assumed "None = Multi-Q" change in these named files only.

- [ ] **Step 2: Run** `cargo test -p core-ffi --test default_eq`. Expected: FAIL.
- [ ] **Step 3: Implement as listed.**
- [ ] **Step 4: Run the tests to see them pass**
  - Run, in turn:
    - `cargo test -p core-ffi --test default_eq`
    - `cargo test -p core-ffi --test new_channel_eq`
    - `cargo test -p core-ffi --test starter`
    - `cargo test -p core-ffi --test plugins`
    - `cargo test -p vizdaw-app --test plugin_prefs`
    - `cargo test -p vizdaw-gpui --test settings_plugins`
    - `cargo test -p vizdaw-mcp --test server`
  - Expected: PASS.
  - **[Windows CI]** `default_eq` and `new_channel_eq` pass with no bundled dir.
- [ ] **Step 5: Lint and commit**

```bash
cargo fmt --check && cargo clippy -p core-ffi -p core-control -p vizdaw-app -p vizdaw-gpui -p vizdaw-mcp --all-targets -- -D warnings
git add crates
git commit -m "feat(eq): Channel EQ is the default EQ on every system; Multi-Q stays as a choice"
```

---

### Task 10: Reverb unit

**Files:**
- Create: `crates/core-dsp/src/units/reverb.rs`, which ports the reference's reverb and adds the Hall tuning of spec §11.2.
- Test: `crates/core-dsp/tests/reverb.rs`
- Modify: `crates/vizdaw-mcp/src/recipes.rs`. The `shared_reverb` step names `builtin:reverb` and says to set its Mix (param 2) to 100.

**Interfaces:** unit `reverb`, category `Reverb`, 9 params, 7 presets, latency 0.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn mix_zero_is_a_bit_exact_null() {}
#[test] fn tail_falls_below_the_bounce_threshold_in_time() { /* decay 1.0 s, pre-delay 0, Mix 100, 0 dBFS impulse: every |sample| after 2.1 s < 1.584_893_2e-5 */ }
#[test] fn tail_reaches_exact_zero() { /* same: all samples after 6.0 s == 0.0 */ }
#[test] fn longer_decay_rings_longer() { /* energy 1–2 s after impulse: decay 4 s > decay 1 s by ≥ 10 dB */ }
#[test] fn each_model_has_its_own_tuning() { /* the three models' impulse responses differ; Hall's first reflection energy arrives later than Room's */ }
#[test] fn model_switch_while_ringing_does_not_click() { /* switch Room→Plate mid-tail: max |y[n]−y[n−1]| around the switch ≤ the pre-switch max */ }
#[test] fn width_zero_is_mono() { /* Width 0: left == right bit-exact */ }
// vizdaw-mcp/tests/server.rs
#[test] fn shared_reverb_names_the_builtin_reverb() {}
```

- [ ] **Step 2–5:** as in the common shape. Also run `cargo test -p vizdaw-mcp --test server`.

---

### Task 11: Delay unit (tempo sync, ping-pong)

**Files:**
- Create: `crates/core-dsp/src/units/delay.rs`:
  - ports the reference's modulated delay;
  - sync, ping-pong and the in-loop low cut are new;
  - the delay memory is 4.0 s per channel, sized in `prepare`.
- Test: `crates/core-dsp/tests/delay.rs`
- Modify: `crates/vizdaw-mcp/src/recipes.rs`. `delay_into_reverb` names `builtin:delay` at Mix 100.

**Interfaces:** unit `delay`, category `Delay`, 10 params, 14 divisions (spec §11.3), 6 presets, latency 0. Also produces `pub const DIVISIONS: [(&str, f64); 14]`, the text and quarters, which Task 15 reuses.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn mix_zero_is_a_bit_exact_null() {}
#[test] fn synced_quarter_echoes_at_exactly_half_a_second_at_120() { /* Sync, 1/4, Mix 100, fb 0, 120 bpm, 48 kHz: impulse at 0 → peak at frame 24_000 exactly, |peak| ≥ 0.9 */ }
#[test] fn every_division_lands_on_its_frame() { /* for each of 14 divisions at 120 bpm: echo frame == round(48_000·0.5·quarters) */ }
#[test] fn free_time_echoes_at_its_ms() { /* Sync off, 110 ms: peak at frame 5280 */ }
#[test] fn synced_time_is_clamped_to_four_seconds() { /* 1/1 at 30 bpm: echo at frame 192_000, not 384_000 */ }
#[test] fn synced_time_follows_a_tempo_jump_with_a_glide() { /* 1 kHz sine through 1/8 at 120 then Transport.tempo_bpm 60 from frame 48_000: by frame 48_000 + 4800 the delay time is 0.5 s ± 1 frame; max |y[n]−y[n−1]| ≤ 2·max |x[n]−x[n−1]| */ }
#[test] fn ping_pong_alternates_sides() { /* impulse on L, 1/8, fb 50: first echo on L only, second on R only */ }
#[test] fn feedback_at_max_never_grows() { /* fb 95, 30 s of noise then silence: peak never exceeds 4× input peak, decays below 1e-5 within 30 s */ }
// vizdaw-mcp/tests/server.rs
#[test] fn delay_into_reverb_names_the_builtin_delay() {}
```

- [ ] **Step 2–5:** as in the common shape, plus `vizdaw-mcp`.

---

### Task 12: Utility unit

**Files:**
- Create: `crates/core-dsp/src/units/utility.rs`, which ports the reference's gain, invert and DC filter. Balance, width and M/S are new.
- Test: `crates/core-dsp/tests/utility.rs`

**Interfaces:** unit `utility`, category `Utility`, 9 params (spec §11.4), 7 presets, latency 0.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn defaults_are_a_bit_exact_null() {}
#[test] fn gain_minus_six_is_exact() { /* 10^(−6/20) on every sample ± 1e-7 */ }
#[test] fn balance_is_unity_at_centre_and_attenuates_one_side() { /* b = +100: L silent (≤ −120 dB), R unity ± 1e-6; b = +50: R unity, L = √2·cos(3π/8) ± 1e-6 */ }
#[test] fn width_zero_equals_mono_and_200_doubles_side() {}
#[test] fn mid_only_and_side_only_match_their_formulas() {}
#[test] fn swap_and_invert_are_exact() {}
#[test] fn dc_filter_removes_offset() { /* +0.25 DC: after 2 s |mean| < 1e-4 */ }
```

- [ ] **Step 2–5:** as in the common shape.

---

### Task 13: Limiter unit (and the `master_limiter` recipe)

**Files:**
- Create: `crates/core-dsp/src/units/limiter.rs`, a port of the sister library's true-peak limiter:
  - the `VecDeque` becomes a fixed-capacity ring;
  - the polyphase interpolator is ported in `crates/core-dsp/src/dsp/true_peak.rs`.
- Test: `crates/core-dsp/tests/limiter.rs`
- Modify: `crates/vizdaw-mcp/src/recipes.rs`. It gets a new recipe, after `parallel_compression`:
  - `name: "master_limiter"`;
  - `title: "Keep the master from clipping"`;
  - its steps: BEGIN; then "Put builtin:limiter on the master with mixer.add_insert and load its preset \"Master −1 dBTP\" with mixer.load_preset in one change: the master is the composer's, so they say yes."; then END.
  - The recipe count is +1.

**Interfaces:** unit `limiter`, category `Dynamics`, 5 params (5 is read-only gain reduction), 5 presets. Latency `round(0.005·sr) + 8`.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn latency_is_fixed_whatever_true_peak_says() {
    for (sr, want) in [(44_100.0, 229), (48_000.0, 248), (96_000.0, 488), (192_000.0, 968)] { /* prepared at sr, TP on and off: latency() == want */ }
}
#[test] fn sample_peak_never_exceeds_the_ceiling_at_any_block_size() { /* ceiling −1, input +12 dB noise and 0 dBFS square bursts; blocks [1,7,64,512,4096]: every |y| ≤ 10^(−1/20) + 1e-6 */ }
#[test] fn true_peak_stays_within_six_tenths_of_a_db() { /* TP on, ceiling −1, inter-sample-heavy signal (fs/4 sine at +6 dB phase-shifted 45°): independent 4× estimate ≤ −0.4 dBTP */ }
#[test] fn below_the_ceiling_it_is_a_pure_delay() { /* −20 dBFS sine, input gain 0: y[n] == x[n − latency] ± 1e-6 after the first latency frames */ }
#[test] fn gain_reduction_reads_back() { /* +12 dB drive into ceiling −1: gain_reduction_db() ≥ 6 */ }
// vizdaw-mcp/tests/server.rs
#[test] fn master_limiter_recipe_is_listed_and_asks() {}
```

- [ ] **Step 2–5:** as in the common shape, plus `vizdaw-mcp`. Bump the recipe count in `recipes_are_a_tool_and_prompts`.

---

### Task 14: Compressor unit (with key input), and the dynamics recipes

**Files:**
- Create: `crates/core-dsp/src/units/compressor.rs`, a port of the sister library's keyed compressor. The SC high-pass and auto makeup are new.
- Test: `crates/core-dsp/tests/compressor.rs`
- Modify: `crates/vizdaw-mcp/src/recipes.rs`:
  - `NO_FITTING` = "If list_plugins has no fitting third-party effect, use VizDAW's built-in one (builtin:…) and say so.";
  - `mix_drums` names `builtin:compressor`;
  - `parallel_compression` names `builtin:compressor` with the preset "Drum Smash" at Mix 100.
  - Update the copy of `NO_FITTING` in `vizdaw-mcp/tests/server.rs`.

**Interfaces:** unit `compressor`, category `Dynamics`, `key_input: true`, 11 params (spec §11.6), 5 presets, latency 0.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn ratio_one_is_transparent() { /* noise: |y−x| ≤ 1e-6 */ }
#[test] fn steady_state_gain_reduction_matches_the_curve() { /* 1 kHz sine peak −10 dBFS, threshold −20, ratio 4, knee 0, attack 1 ms, release 500 ms, makeup 0: output peak over 1.0–1.5 s == −17.5 ± 0.5 dBFS */ }
#[test] fn auto_makeup_adds_its_formula() { /* threshold −20, ratio 4: +7.5 dB ± 0.1 on a signal below threshold */ }
#[test] fn the_key_drives_the_detector_when_given() { /* input −30 dBFS sine (below threshold), key 0 dBFS: with key → ≥ 10 dB reduction; key None → none */ }
#[test] fn removing_the_key_returns_to_internal_detection() { /* key given for 1 s then None: within release + 50 ms gain is back to unity ± 0.1 dB */ }
#[test] fn sc_high_pass_ignores_low_key_content() { /* key 40 Hz at 0 dBFS, SC HPF 300 Hz: reduction ≤ 2 dB; at 20 Hz (off): ≥ 10 dB */ }
#[test] fn mix_zero_is_the_dry_signal() {}
// vizdaw-mcp/tests/server.rs
#[test] fn dynamics_recipes_name_the_builtin_compressor() {}
```

- [ ] **Step 2–5:** as in the common shape, plus `vizdaw-mcp`.

---

### Task 15: Modulation unit (chorus, flanger, phaser)

**Files:**
- Create: `crates/core-dsp/src/units/modulation.rs`, which ports the reference's chorus, flanger and phaser with the delay reads switched to cubic Hermite.
- Test: `crates/core-dsp/tests/modulation.rs`

**Interfaces:** unit `modulation`, category `Modulation`, 11 params (spec §11.7), 6 presets, latency 0. Reuses `delay::DIVISIONS` for Division.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn mix_zero_is_a_bit_exact_null() {}
#[test] fn chorus_with_zero_depth_is_a_pure_delay() { /* depth 0, fb 0, Mix 100, delay 12 ms: y[n] == x[n − 576] ± 1e-6 (cubic read at an integer is exact) */ }
#[test] fn flanger_feedback_makes_comb_peaks() { /* Flanger, depth 0, delay 2 ms, fb 60: response at 500 Hz exceeds 250 Hz by ≥ 6 dB */ }
#[test] fn phaser_notches_move_with_the_lfo() {}
#[test] fn synced_rate_completes_one_cycle_per_division() { /* Sync, 1/1 at 120 bpm: LFO period 2.0 s ± 1 frame (measured by the phaser's notch sweep) */ }
#[test] fn mode_switch_does_not_click() {}
#[test] fn spread_zero_keeps_left_and_right_equal_on_mono_input() {}
```

- [ ] **Step 2–5:** as in the common shape.

---

### Task 16: Gate unit (with key input)

**Files:**
- Create: `crates/core-dsp/src/units/gate.rs`, a port of the sister library's keyed gate. Hysteresis and the SC low-pass are new.
- Test: `crates/core-dsp/tests/gate.rs`

**Interfaces:** unit `gate`, category `Dynamics`, `key_input: true`, 10 params (spec §11.8), 4 presets, latency 0.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn below_threshold_it_closes_to_its_range() { /* −60 dBFS sine, threshold −40, ratio 100, range 60: after hold + release + 100 ms, output = input − 60 ± 1 dB */ }
#[test] fn above_threshold_it_opens_to_unity() { /* −20 dBFS: unity ± 0.1 dB after attack + 5 ms */ }
#[test] fn hysteresis_stops_chatter() { /* level alternating −39/−41 dBFS every 20 ms, threshold −40, hysteresis 4: open/close transitions ≤ 1 over 2 s; hysteresis 0: ≥ 10 */ }
#[test] fn hold_keeps_it_open() { /* burst then silence: unity until hold ms ± 1 frame */ }
#[test] fn the_key_opens_it_when_given() { /* input −60, key −10: open; key None: closed */ }
#[test] fn sc_filters_shape_the_key() { /* key 50 Hz at −10 dBFS, SC HPF 500: stays closed; at 20 (off): opens */ }
```

- [ ] **Step 2–5:** as in the common shape.

---

### Task 17: Saturator unit (oversampling, restart on latency)

**Files:**
- Create:
  - `crates/core-dsp/src/units/saturator.rs`, which ports the reference's shaper. The curves and asymmetry follow spec §11.9.
  - `crates/core-dsp/src/dsp/oversample.rs`, which is new code:
    - 31-tap halfband stages, Kaiser β 8.0;
    - the Kaiser-sinc design may reuse `dsp/true_peak.rs`'s ported prototype design;
    - 2× = one stage and 4× = two;
    - padding to whole frames.
- Test:
  - `crates/core-dsp/tests/saturator.rs`
  - `crates/core-host/tests/builtin.rs` (add one test)

**Interfaces:** unit `saturator`, category `Distortion`, 7 params (7 Oversampling, `affects_latency`, not automatable), 5 presets. Latency: 0, 15 or 23.

- [ ] **Step 1: Write the failing tests**

```rust
#[test] fn latency_per_oversampling_setting() { /* Off 0, 2× 15, 4× 23 at 44.1, 48 and 96 kHz */ }
#[test] fn mix_zero_is_the_input_delayed_by_the_latency() { /* bit-exact for each setting */ }
#[test] fn near_linear_drive_puts_the_impulse_at_the_latency() { /* Soft, drive 0, impulse 0.01: argmax |y| == latency for 2× and 4× */ }
#[test] fn oversampling_cuts_aliasing_by_twenty_db() { /* 15 kHz sine at −6 dBFS, Hard, drive 24, 48 kHz: goertzel_db at 3 kHz with 4× is ≥ 20 dB below Off */ }
#[test] fn each_curve_matches_its_formula_at_low_level() { /* Off, drive 0, 0.1 DC-free sine: Soft ≈ tanh, Tape ≈ (2/π)atan(πu/2), Tube negative half ≈ tanh(0.7u)/0.7, Hard clamps */ }
#[test] fn asymmetry_adds_even_harmonics_and_no_dc() { /* 1 kHz: 2 kHz Goertzel rises ≥ 20 dB from asym 0 to 50; mean after 1 s |m| < 1e-4 */ }
// core-host/tests/builtin.rs
#[test] fn saturator_oversampling_change_restarts_and_pdc_follows() { /* host: set 7 to 4× → idle restart → info().latency == 23; PluginEffect::latency() == 23 */ }
```

- [ ] **Step 2–5:** as in the common shape. Also run `cargo test -p core-host --test builtin`.

---

### Task 18: Manual pages (branch `help-manual`)

**Files** (in `/Users/lattawb/workspace/vizdaw-help`, branch `help-manual`; commit there, not on `plugin-suite`):
- Create, in `docs/manual/`:
  - `built-in-effects.md`
  - `channel-eq.md`
  - `reverb.md`
  - `delay.md`
  - `utility.md`
  - `limiter.md`
  - `compressor.md`
  - `modulation.md`
  - `gate.md`
  - `saturator.md`
- Modify, in `docs/manual/`:
  - `instruments-and-plug-ins.md`
  - `mixer.md`
  - `co-producer.md`
  - `index.md`
  - `COVERAGE.md`

**Front matter** for each unit page:

```yaml
---
title: Reverb
topic: reverb
status: upcoming
commands: [mixer.add_insert, mixer.set_param, mixer.load_preset]
---
```

- `compressor.md` and `gate.md` also list `mixer.set_sidechain`.
- `channel-eq.md` also lists `mixer.set_eq` and `plugins.default_eq`.
- `built-in-effects.md` lists `mixer.load_preset`.
- Remove `status: upcoming` when `plugin-suite` merges into `next`.

**Content.** Use the house style (see `midi-effects.md`): short sections, bold UI names and `[[cmd:…]]` links. Each unit page has:
- "What it is for";
- "Parameters": a table of name, ID, range with unit, default, and what it does;
- "Presets";
- "Latency";
- "Co-Producer": `builtin:<id>`, and the parameter IDs to use with `mixer.set_param`.

Page-specific content:
- `utility.md` says Balance is unity at centre, unlike the strip's pan, which is −3 dB at centre.
- `limiter.md` explains true peak against sample peak, and the master latency.
- `compressor.md` and `gate.md` give the key example: "duck a pad from the kick" and "gate a pad from a hi-hat track".
- `delay.md` explains sync on tempo changes, the 4 s ceiling and plain-word divisions.
- `saturator.md` explains Oversampling and latency.
- `mixer.md`:
  - Channel EQ is the default;
  - Multi-Q is an extra on macOS and Linux;
  - "A song that uses Multi-Q opens on Windows with that slot passing audio unchanged; its settings are kept. Use Replace… to put Channel EQ there."
- `COVERAGE.md`: the command and covered counts each rise by one from what the page says at the time, because `midi-regions` may have changed them. Add a `mixer.load_preset` row (Mixer, Load Preset, `built-in-effects.md`, plus each unit page).

- [ ] **Step 1: Write the pages.**
- [ ] **Step 2: Check the names.**
  - Run the Global Constraints name check over `/Users/lattawb/workspace/vizdaw-help/docs/manual/*.md`. Expected: no hits.
  - Check every `[[cmd:…]]` against the registry:

    ```
    grep -o '\[\[cmd:[a-z_.]*\]\]' docs/manual/*.md | sort -u
    ```

    Each must exist in `COMMANDS`.
- [ ] **Step 3: Commit** on `help-manual`:

```bash
git -C /Users/lattawb/workspace/vizdaw-help add docs/manual
git -C /Users/lattawb/workspace/vizdaw-help commit -m "docs(manual): built-in effects, one page per unit (upcoming)"
```

---

### Task 19: Owner listening checks, controller screen checks, backlog

**Files:**
- Modify:
  - `docs/testing/manual-checks.md`: a new section, "Built-in effects (any system)", after Windows. First commit any uncommitted owner edits to `docs/testing` (memory rule).
  - `docs/testing/controller-checks.md`
  - `docs/feature-backlog.md`

**Manual-check rows P1–P12:**

| # | What to do | What should happen |
|---|---|---|
| P1 | Channel EQ: Flat, then each preset on a mixed loop | Each one sounds like its name, with no clicks when switching |
| P2 | Reverb: each model and preset on a dry piano, on a bus at Mix 100 | Room, Hall and Plate are distinct and smooth. No metallic ring at Decay 4 s |
| P3 | Delay: Dotted Eighth at 100 bpm, then change the tempo | The echoes stay in time. The change glides, with no click |
| P4 | Utility: Mono, Swap L/R and Flip Polarity on a stereo loop | Each one does what it says. The defaults sound identical to off |
| P5 | Limiter: Master −1 dBTP on a loud mix, then bounce | It holds −1 dBTP with no pumping. The bounce matches playback |
| P6 | Compressor: Gentle Bus on a mix; Sidechain Pump on a pad keyed from the kick | It glues gently. The pad ducks on each kick |
| P7 | Modulation: each preset on a clean guitar or electric piano | Chorus, flanger and phaser are distinct, with no zipper noise when sweeping Rate |
| P8 | Gate: Drum Gate on a tom with bleed; Keyed Trance Gate from a hi-hat | No chatter. The pad opens on each hat |
| P9 | Saturator: each curve at drive 18 on a bass, then Oversampling Off against 4× | Warm to crunchy. 4× is cleaner on the top end |
| P10 | Automate a filter or frequency parameter, and watch the lane | The lane label shows Hz. The sweep sounds smooth |
| P11 | Windows: a new song's new channel | It has Channel EQ in its EQ slot |
| P12 | Windows: open a song made on macOS with Multi-Q, save, and reopen on macOS | On Windows the EQ passes audio. Back on macOS, Multi-Q has its settings |

All rows start with Status **open**.

**Controller checks:**
- the Built-in folder in the insert menu;
- the choice pop-up;
- the Preset pop-up;
- a log slider at mid-travel reading the geometric mean;
- the gain-reduction row moving.

**Backlog entries:**
- user presets;
- custom panels (GR/curve, EQ curve, Reverb, Delay);
- DAWproject mapping and round trip for built-ins;
- Equalizer import → Channel EQ;
- compressor lookahead;
- a CLAP export of `core-dsp`;
- second-wave units: de-esser, tuner, loudness meter, drum and subtractive synths, sampler.

- [ ] **Step 1: Write the rows and entries.**
- [ ] **Step 2: Check the names** with the Global Constraints name check over the three files. Expected: no hits.
- [ ] **Step 3: Commit**

```bash
git add docs/testing docs/feature-backlog.md
git commit -m "docs(testing): listening and screen checks for the built-in effects; backlog"
```

---

## Self-review notes

**Spec coverage:**

| Spec section | Task(s) |
|---|---|
| §7 format | 3 |
| §8 crate and adapter | 2, 4 |
| §9 RT | 2, 4, and every unit task through the conformance suite |
| §10 tapers, text, presets, state | 3, 4, 5, 6 |
| §11 units | 8, 10–17 |
| §12 editor | 5, 6 |
| §13 sidechain | 4, 14, 16 |
| §13 sync | 11, 15 |
| §13 latency | 13, 17 |
| §13 default EQ, Multi-Q on Windows | 9 |
| §14 licences | 1, and each port's `SOURCE` line |
| §15 Co-Producer | 6, 7, 9, 10, 11, 13, 14 |
| §16 manual and checks | 18, 19 |
| §18 tests | as named |

**Platform-only checks:**
- **[macOS CI]:** `platform-macos/tests/au.rs` compiles with `sidechain_routed`. The Multi-Q choice is offered where the bundle exists.
- **[Windows CI]:** `licences\THIRD-PARTY.txt` is in the download, and `default_eq` / `new_channel_eq` pass with no bundled dir.
- Everything else runs on the Linux box.
