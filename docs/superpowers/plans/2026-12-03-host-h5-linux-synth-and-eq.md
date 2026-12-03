# Host Track H5: Built-in Synth and EQ on Linux Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On Linux the Built-in Synth sounds, and new channels get the bundled Multi-Q EQ, with the same songs as on the Mac.

**Architecture:** A new pure-Rust crate, `core-synth`, wraps a SoundFont player as an engine `InstrumentNode`. It builds and is tested on both platforms and is used off macOS only. A pinned script fetches a General MIDI SoundFont into `target/`; nothing large enters the repo. `scripts/build-multiq.sh` learns Linux, and `core_host::bundled::dir` learns the Linux install layout. Songs don't change: they already hold a General MIDI program and channel, and Multi-Q's CLAP ID.

**Tech Stack:** Rust 2024; `rustysynth` `=1.3.8`; CMake, Ninja and the JUCE Linux packages for Multi-Q.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` §2a and §2b (owner, 2026-11-23); the gaps row "The bundled default EQ is AU-only" in `2026-11-22-parity-checklist.md`; `2026-11-13-multiq.md` for the EQ's rules.

**Order:** after H4 by default, but it needs nothing from H4. It needs H3 only for live playback: **bounce on Linux doesn't use an audio device, so the synth can be heard from a bounced file first.** H6 packages what this slice builds.

## Candidates (checked on the web, 2026-12-03)

**Players**

| Crate | Facts | Verdict |
|---|---|---|
| `rustysynth` 1.3.8 | MIT, pure Rust, no dependencies, "suitable for both real-time and offline synthesis" ([docs](https://docs.rs/crate/rustysynth/latest)). The voice pool is built up front and reused ([voice_collection.rs](https://docs.rs/crate/rustysynth/latest/source/src/voice_collection.rs)). Pitch-bend range by RPN 0; channel 10 plays bank 128 ([channel.rs](https://docs.rs/crate/rustysynth/latest/source/src/channel.rs)). No SF3 ([soundfont.rs](https://docs.rs/crate/rustysynth/latest/source/src/soundfont.rs)), and its page lists no modulator support. 16 to 192 kHz, block 8 to 1024, 8 to 256 voices ([settings](https://docs.rs/crate/rustysynth/latest/source/src/synthesizer_settings.rs)) | **Chosen** |
| `oxisynth` 0.1.0 | LGPL-2.1, pure Rust, SF3 by a feature, seven or so dependencies, last release 2025-05 ([Cargo.toml](https://docs.rs/crate/oxisynth/latest/source/Cargo.toml)) | Compatible (the FSF lists LGPL-2.1 with GPLv3); the fallback if Task 1 fails |
| `xsynth-core` 0.4 | Made for very high voice counts | Not needed |
| A C library (FluidSynth) | LGPL, but a system library to package and an allocator to trust | Rejected |

**SoundFonts**

| Font | Licence | Size | Verdict |
|---|---|---|---|
| **Fluid (R3) GM** | MIT, per Debian ([copyright](https://metadata.ftp-master.debian.org/changelogs/main/f/fluid-soundfont/fluid-soundfont_3.1-6_copyright)) | 145 MB installed, 117 MB packed ([package](https://packages.debian.org/sid/fluid-soundfont-gm)) | **Chosen:** plain SF2, all GM programs, a clear licence, a source archive that stays put |
| MuseScore General | MIT, parts public domain or CC0, with a list of sample sources | SF2 206 MB, SF3 38 MB ([files](https://ftp.osuosl.org/pub/musescore/soundfont/MuseScore_General/)) | Second choice. SF3 needs a Vorbis step |
| Fluid (R3) Mono | MIT | SF3, 23 MB ([package](https://packages.debian.org/sid/fluidr3mono-gm-soundfont)) | Smaller but lossy; needs SF3 |
| GeneralUser GS | Its own free terms, but the author "can't be fully certain of every sample's origin" ([licence](https://raw.githubusercontent.com/mrbumpy409/GeneralUser-GS/main/documentation/LICENSE.txt)), and it relies on modulators | 31 MB in memory | Rejected: unclear origin, and the player would play it wrong |
| TimGM6mb | GPL version 2, with no "or later" ([copyright](https://metadata.ftp-master.debian.org/changelogs/main/t/timgm6mb-soundfont/timgm6mb-soundfont_1.3-5_copyright)) | about 6 MB | Rejected: GPL-2.0-only beside GPL-3.0-only |
| FreePats GM | GPLv3 or later with an exception | 307 MB SF2, 45 melodic entries ([page](https://freepats.zenvoid.org/SoundSets/general-midi.html)) | Rejected: incomplete and larger |

## Rulings

1. **macOS keeps its system synth.** The two platforms sound different; notes, programs, levels within a few dB, and songs are the same. *If wrong:* the crate already builds on the Mac, so one line in `MacSinks`.
2. **Same sounds, same saved values.** `BuiltinSound::program_and_channel` (`crates/core-ffi/src/builtin_sound.rs:40`) is the only map: Piano 0, Bass 33, Pad 89, Lead 80 on channel 0, Drums 0 on channel 9. No song format change. Any other GM program a song or MIDI file holds plays too.
3. **A 142 MB font in the package.** It is loaded once per process, shared by every synth, off the audio thread. *If wrong* (size): change the pin to another SF2; or, later, unpack an SF3 at build time.
4. **No font, no silence without a word.** A plain `cargo` build has none. The destination then shows the engine's usual "can't play" fault with `The Built-in Synth's sounds are not in this build. Run scripts/fetch-soundfont.sh.`
5. **Block size 32 inside the player, 128 voices, its reverb and chorus on.** Our node splits each render at MIDI offsets; the player then starts a note at the next 32-frame edge, at most 0.67 ms late at 48 kHz. *If wrong:* 16, at more CPU.
6. **The fault text is a new `BackendError::Sounds(String)`,** printed as it is. H3 touches the same enum: additive, at the end.
7. **Where things live on Linux,** for an executable at `<prefix>/bin/`: `<prefix>/lib/vizdaw/plugins/Multi-Q.clap`, `<prefix>/share/vizdaw/sounds/FluidR3_GM.sf2`, `<prefix>/share/vizdaw/Licences/` (already in `licences.rs`). H6 fills them. *If wrong:* two constants.
8. **Multi-Q on Linux is CLAP only, x86_64,** from the same pins as the Mac's. "Install Multi-Q for other apps" stays an AU feature and stays unavailable on Linux. *If wrong:* a copy into `~/.clap` is a small later row.
9. **Offline mode keeps its recording sink.** `VIZDAW_AUDIO=offline` and every existing test are unchanged, so no golden render changes.

## Global Constraints

- **Real-time rules:** on the render thread no allocation, lock, file access, logging or panic. That covers `midi`, `render`, `reset` and `skip`. `rt_alloc_synth` (Task 1) proves it, with all 16 channels and voice stealing.
- **Licences:** only what the tables mark Chosen. The licence texts travel with the font and the plug-in (`licences/` in each output folder). `LICENSE` is never edited.
- **Nothing large or binary in git.** The font and Multi-Q are built into `target/`. Test fonts are made in code.
- **No brand names** in repo or UI text. "Multi-Q", "Dusk Audio" and "JUCE" exist already; the font's file name is allowed because it is a file name, and its holders are named in licence notices only. The UI says "Built-in Synth".
- **Every cargo command runs under the process-group alarm,** in the foreground, with `export PATH="$HOME/.cargo/bin:$PATH"`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p core-synth
  ```
  1500 s for one target, 3000 s for a crate, clippy or the e2e; 142 is a hang. The scripts that download or build C++ run under it too, at 3000.
- **Before every commit:** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; on the Mac also `cargo clippy -p core-synth -p core-host -p core-ffi --tests --target x86_64-unknown-linux-gnu -- -D warnings`; the task's tests. `core-synth` denies what `core-media` denies (`unwrap_used`, `expect_used`, `indexing_slicing`, `panic`, missing docs).
- **Safety:** tests that load Multi-Q run in a temporary home (`support/temp_home.rs`). Never install a plug-in or a font into the real home. No GUI tools. Don't push.
- **Review pace (owner):** crashes, data loss, wrong overwrites or results only.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## What each task needs

| Task | Where | Can start now |
|---|---|---|
| 1 The synth node | Box or Mac | Yes |
| 2 The font | Box or Mac, with network | Yes |
| 3 Finding it, and the engine's sinks | Box or Mac | After 1 and 2 |
| 4 Multi-Q builds on Linux | **Box** (or CI) | Yes, beside 1 to 3, once the packages are in |
| 5 Multi-Q is found and tested on Linux | **Box** (or CI) | After 4 |
| 6 CI and docs | CI | Last |

Packages for Task 4 on Ubuntu 26.04 (the box) and in CI. The list is [JUCE 8.0.4's own](https://raw.githubusercontent.com/juce-framework/JUCE/8.0.4/docs/Linux%20Dependencies.md) without curl, WebKit, JACK, LADSPA and OpenGL, which Multi-Q's build turns off or doesn't link:
```
sudo apt-get install -y cmake ninja-build g++ pkg-config libasound2-dev libfreetype-dev libfontconfig1-dev libx11-dev libxcomposite-dev libxcursor-dev libxext-dev libxinerama-dev libxrandr-dev libxrender-dev
```
If the configure step names another package, add it to CI and report it.

**Shared files:** `Cargo.lock`; `core-engine/src/backend.rs` and `error.rs` (H3 adds too: keep to one variant); `core-ffi/src/host.rs` and the new Linux sinks of H3. **H3 calls `core_synth::instrument` for `TargetKind::BuiltinSynth`.** Whichever slice merges second adds that one line, and tests it. `.github/workflows/ci.yml` is H3's, H4's and H6's too.

## Review Focus

1. **A song that plays more notes than there are voices:** the oldest are taken, nothing allocates or stops. Task 1.
2. **Note-off in the same block as its note-on, and 2 000 events in one block:** no stuck note. Task 1.
3. **A tempo-long sustain pedal and Stop:** `reset` silences the synth within its release. Task 1.
4. **The font is missing, cut short or another file (crash):** a fault sentence, never a panic. Task 3.
5. **A Mac song with Multi-Q settings opened on Linux, saved, and opened on the Mac again (data loss):** the state blob and parameters survive. Task 5.

## File Structure

| File | Responsibility |
|---|---|
| `crates/core-synth/` (new): `src/{lib,node,font}.rs`, `tests/{node,rt_alloc_synth,gm_font}.rs`, `tests/common/mod.rs` | the node; the shared font; a tiny SF2 builder |
| `scripts/fetch-soundfont.sh` (new), `scripts/licence-texts/` | the pinned font |
| `crates/core-ffi/src/synth_sinks.rs` (new), `bounce.rs` | Linux's bounce sinks |
| `scripts/build-multiq.sh`, `crates/core-host/src/bundled.rs` | Multi-Q on Linux |

---

### Task 1: The synth node

**Files:** Create `crates/core-synth/{Cargo.toml,src/lib.rs,src/node.rs,tests/common/mod.rs,tests/node.rs,tests/rt_alloc_synth.rs}`.

**Interfaces:**
- Consumes: `core_engine::backend::{InstrumentNode, StereoBuf}`, `core_engine::rt_check`.
- Produces, in `core_synth`:
  ```rust
  pub struct GmSynth { /* … */ }
  impl GmSynth {
      /// `Err` outside the player's 16–192 kHz, in words.
      pub fn new(font: &Arc<rustysynth::SoundFont>, sample_rate: f64, max_frames: u32) -> Result<GmSynth, String>;
  }
  impl InstrumentNode for GmSynth { /* midi, render, reset; latency 0, one output */ }
  ```
- `tests/common`: `pub fn tiny_font() -> Vec<u8>`: an SF2 built in code, with presets (bank 0, programs 0, 33, 80, 89; bank 128, program 0), each looping a one-cycle wave of its own pitch.

**Rules**
- `midi` stores into a queue made in `new` (4096 messages of up to 3 bytes and an offset). When it is full, the message is applied at once instead of dropped.
- `render` plays up to each offset, applies the message, and goes on; offsets past the end apply at the end. Frames past `max_frames` are silenced, as `DlsSynth::render` does.
- SysEx: GM System On (`F0 7E 7F 09 01 F7`) resets the player. Others are ignored. Program change, CC, pitch bend and note messages go to `process_midi_message`; channel and poly pressure are ignored by the player (report it).
- `reset`: CC 123 and 121 on all channels, as `DlsSynth::reset`. Non-finite output samples become 0.

- [ ] **Step 1: Write the failing tests** (`node.rs`), all at 48 kHz on `tiny_font`:
  ```rust
  #[test]
  fn a_note_sounds_from_its_offset() {
      let mut s = synth();
      s.midi(100, &[0x90, 60, 100]);
      let out = render(&mut s, 512);
      assert!(out.left[..96].iter().all(|v| *v == 0.0));
      assert!(rms(&out.left[200..512]) > 0.001);
  }
  ```
  - `each_sound_plays_its_own_program`: for each of (0,0), (33,0), (89,0), (80,0) and (0,9): program change then note 60; the measured pitch is that preset's;
  - `the_kit_ignores_the_channel_zero_program`; `bank_select_then_back_plays_program_0`;
  - `pitch_bend_range_by_rpn` (12 semitones, full bend: an octave);
  - `a_note_on_and_off_in_one_block_ends` and `a_full_queue_leaves_no_note` (2 000 pairs in one block, then 2 s: RMS under 1e-5) (Review Focus 2);
  - `reset_ends_held_and_pedalled_notes` (under 1e-5 within 2 s) (Review Focus 3);
  - `block_sizes_do_not_lose_notes`: 1, 31, 64, 4096 frames;
  - `a_rate_the_player_lacks_is_refused`: 8 000 and 384 000;
  - `rt_alloc_synth.rs`: with `CountingAlloc` armed, 2 000 blocks of 256 notes on 16 channels, steals, controllers, SysEx and `reset`: 0 allocations (Review Focus 1). If the player allocates, stop and report: the fallback is `oxisynth`.
- [ ] **Step 2: Run** `cargo test -p core-synth`. Expected: it doesn't compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p core-synth`. Expected: PASS.
- [ ] **Step 5: Commit** `synth: a SoundFont player as an instrument node`.

### Task 2: The pinned SoundFont

**Files:** Create `scripts/fetch-soundfont.sh`.

**Interfaces:** Produces `target/soundfont/out/FluidR3_GM.sf2` and `target/soundfont/out/licences/{COPYING.txt,SOURCE.txt}`, and a `stamp`, in the style of `build-multiq.sh` (pins at the top, a stamp written last, "up to date").

**Pins** (Debian's `.dsc`, [read 2026-12-03](https://deb.debian.org/debian/pool/main/f/fluid-soundfont/fluid-soundfont_3.1-6.dsc)): `fluid-soundfont_3.1.orig.tar.gz`, 134 835 922 bytes, SHA-256 `2621acaa1c78e4abdb24bdd163230cc577e61276936d6aa6e3180582142f0343`. From `https://deb.debian.org/debian/pool/main/f/fluid-soundfont/`, else the same file from `https://snapshot.debian.org/`.

- [ ] **Step 1: Write it.** Works with bash 3.2 on macOS and bash on Linux: `sha256sum`, or `shasum -a 256` when it is missing. Downloads to `.part`, checks, then extracts only the GM font and the licence file. Records the SF2's own digest in the script (`SF2_SHA256`) after the first verified extraction, and checks it from then on. `SOURCE.txt` names the URL, both digests and the holders.
- [ ] **Step 2: Run** it twice. Expected: the files, then "soundfont: up to date". `file` says RIFF; `COPYING.txt` is the MIT text. If the archive's licence isn't MIT, stop and report.
- [ ] **Step 3: A wrong digest fails:** change one digit in the pin, remove the stamp and the archive; the script exits 1 and leaves no file. Put it back.
- [ ] **Step 4: Commit** `scripts: fetch the General MIDI SoundFont`.

### Task 3: The font is found, and the engine plays it

**Files:** Create `crates/core-synth/src/font.rs`, `crates/core-synth/tests/gm_font.rs`, `crates/core-ffi/src/synth_sinks.rs`; modify `crates/core-engine/src/error.rs`, `crates/core-ffi/{Cargo.toml,src/lib.rs,src/bounce.rs}`, `crates/vizdaw-gpui/src/lib.rs`.

**Interfaces:** Produces:
```rust
// core_synth
pub const FONT_ENV: &str = "VIZDAW_SOUNDFONT";
pub fn font_path_from(env: Option<OsString>, exe: Option<&Path>) -> Option<PathBuf>; // the env file, else Ruling 7's place
pub fn load(path: &Path) -> Result<Arc<SoundFont>, String>;
/// Loads the font once on a thread of its own, so the first Play doesn't wait.
pub fn preload();
/// A Built-in Synth. Control thread only. Loads the font if `preload` hasn't.
pub fn instrument(sample_rate: f64, max_frames: u32) -> Result<Box<dyn InstrumentNode>, BackendError>;
// core_engine::error::BackendError
#[error("{0}")] Sounds(String),
// core_ffi::synth_sinks (not macOS): SinkFactory; BuiltinSynth -> core_synth::instrument, no MIDI ports
pub struct SynthSinks;
```

- [ ] **Step 1: Write the failing tests.**
  - `font.rs` unit tests: the env file wins, an empty or missing one doesn't count; `<prefix>/bin/x` finds the Ruling 7 place; `target/debug/x` finds nothing.
  - `gm_font.rs`: `broken_fonts_are_refused` (Review Focus 4): an empty file, a WAV, `tiny_font` cut at every 64th byte and with 200 random byte changes: `Err` or a font that renders without a panic, under 2 s in all. `load` uses `catch_unwind`, and refuses a file over 1 GB.
  - `gm_font.rs`, with the real font from `FONT_ENV` (skipped without it; `VIZDAW_REQUIRE_SOUNDFONT=1` makes that a failure): `the_whole_gm_set_sounds`: every program 0–127 on channel 0 and notes 35–81 on channel 9 give RMS over −70 dBFS. `the_five_sounds_differ_and_are_level`: each of the five plays C3 (drums: note 38) with peaks between −30 and −3 dBFS.
  - `core-ffi`, off macOS: `tests/synth_sinks.rs`: `SynthSinks` makes an instrument with a font (`FONT_ENV` at `tiny_font`, in a child process), and Ruling 4's sentence without one; a bounce of the demo song with `VIZDAW_AUDIO` unset gives a WAV that isn't silent. Model it on `bounce.rs`; if `test-hooks` forces offline there, drive the bounce engine through a `pub(crate)` seam and say so.
- [ ] **Step 2: Run** them. Expected: they don't compile.
- [ ] **Step 3: Implement.** `bounce.rs` `sinks()` (:842) gets a Linux arm, `SilentMidi(SynthSinks)`, when not offline. `vizdaw-gpui`'s `run_app` calls `preload()` off macOS unless offline. Set the player's master volume so the demo song's bounce peaks within 3 dB of the Mac's bounce of it, and write both numbers in the report (the controller bounces the Mac one).
- [ ] **Step 4: Run** `cargo test -p core-synth -p core-engine`, and `cargo test -p core-ffi` on the box (or CI). Expected: PASS.
- [ ] **Step 5: Commit** `linux: the Built-in Synth plays a General MIDI SoundFont`.

### Task 4: Multi-Q builds on Linux

**Files:** Modify `scripts/build-multiq.sh`.

**Rules**
- The same pins. On Linux: target `MultiQ_CLAP` only, `BUILD_AU=OFF`, no `CMAKE_OSX_DEPLOYMENT_TARGET`. The output `Multi-Q.clap` is **one file**, not a folder: every `-d` test becomes `-e`.
- `ditto` becomes `cp -R` on Linux, and `shasum -a 256` becomes a `sha256()` helper. `HOME` stays the temporary one. Another system than these two still prints a line and exits 0.
- The licence list on Linux has no `AudioUnitSDK`. `SOURCE.txt` says "CLAP" and lists the Linux command. Bump `LICENCES`, and make the stamp hold the system name.
- After the build the script checks, and fails otherwise: `ldd` shows no "not found"; `readelf -d` needs none of curl, WebKit, GTK or JACK; `nm -D` exports `clap_entry`; the instruction set is baseline x86-64 (no `-march=native` in `build.ninja`). JUCE is AGPLv3, CLAP and the extensions are MIT, and Multi-Q is GPL-3.0: the same combination the Mac ships.
- If JUCE 8.0.4 doesn't compile with the box's newest GCC, use `clang++` (21 is there) by `CMAKE_CXX_COMPILER` before touching a pin. A patch is the last resort, kept in `scripts/` and named in `SOURCE.txt`.

- [ ] **Step 1: Run the script on the box as it is.** Expected: "multiq: macOS only".
- [ ] **Step 2: Change it,** run it twice: built, then "up to date". `ls target/multiq/out` shows `Multi-Q.clap`, `licences`, `stamp`.
- [ ] **Step 3: On the Mac** run it once from a clean `out` (the stamp changed). `find target/multiq/out -type f | sort` is as before, and the four "Bundled Multi-Q tests" of `ci.yml` pass.
- [ ] **Step 4: Commit** `scripts: build Multi-Q's CLAP on Linux`.

### Task 5: Multi-Q is found and tested on Linux

**Files:** Modify `crates/core-host/src/bundled.rs`; tests `crates/core-host/tests/{bundled,multiq}.rs`, `support/temp_home.rs`, `crates/core-ffi/tests/{multiq_render,new_channel_eq}.rs`, `crates/vizctl/tests/e2e_gpui.rs:4867`.

**Interfaces:** Produces `dir_from`'s third case: an `exe` in `<prefix>/bin/` with a folder `<prefix>/lib/vizdaw/plugins`, off macOS only. The environment variable still wins.

- [ ] **Step 1: Write the failing test** in `bundled.rs`: `the_linux_prefix_is_found` (found; not with another parent name than `bin`; not when the folder is missing). `dir_from` takes `mac: bool` so it runs on both platforms; update its callers.
- [ ] **Step 2: Run** `cargo test -p core-host --test bundled`. Expected: FAIL.
- [ ] **Step 3: Implement.** `temp_home::crash_log_folder` gets its Linux folder (JUCE's `userApplicationDataDirectory` there is `~/.config`; check it with one run and write what it was). Set `XDG_CONFIG_HOME` in the child too.
- [ ] **Step 4: Take the macOS gates off** `multiq.rs`, `multiq_render.rs` and the two `new_channel_eq.rs` items (:11, :376, :384). The committed `multiq-params.json` must match unchanged: the same IDs, ranges and defaults, or songs aren't portable. A difference stops the task.
- [ ] **Step 5: Portability test** (Review Focus 5), in `multiq.rs`: `a_mac_state_loads_here`. Dump a state with three changed bands on the Mac into `crates/core-host/tests/data/multiq-state.b64` (under 20 KB of text; the dump is a `VIZDAW_MULTIQ_DUMP` run, as the table's). On both platforms: load it, read the three values back within 1e-4, save, load again, the same values.
- [ ] **Step 6: The e2e** `gpui_plugin_inserts_and_eq_over_the_channel` uses Multi-Q whenever `target/multiq/out/Multi-Q.clap` exists, on either platform. `gpui_multiq_install_and_switch…` keeps its Mac route.
- [ ] **Step 7: Run on the box:** `VIZDAW_BUNDLED_PLUGINS=$PWD/target/multiq/out cargo test -p core-host --test multiq -- --ignored`; the same for `core-ffi`'s `new_channel_eq` and `multiq_render`; and both changed test files on the Mac. Expected: PASS.
- [ ] **Step 8: Commit** `linux: new channels get the bundled Multi-Q`.

### Task 6: CI and the docs

- [ ] **CI** (`ci.yml`, both legs where marked): the Multi-Q cache, build and "Bundled Multi-Q tests" steps run on Linux too (without `platform-macos`), with the package list above; a "SoundFont (cached)" step on both legs (`target/soundfont/out`, key `hashFiles('scripts/fetch-soundfont.sh')`) and `scripts/fetch-soundfont.sh`; `VIZDAW_SOUNDFONT` and `VIZDAW_REQUIRE_SOUNDFONT` for `cargo test -p core-synth`. Add `rt_alloc_synth` to the real-time step.
- [ ] **Notices:** `scripts/third-party-notices.sh` is H6's Task 1; here only check that `target/soundfont/out/licences` and `target/multiq/out/licences` hold every text.
- [ ] **README:** "Building from source" gets the two scripts and `VIZDAW_SOUNDFONT`, `VIZDAW_BUNDLED_PLUGINS` for a `cargo run` on Linux.
- [ ] **Checklist:** the gap "The bundled default EQ is AU-only" is closed; `plugins.install_multiq` stays "unavailable on Linux (AU only)". **Backlog:** a row for leftovers (Task 1's pressure messages, the install for other apps, SF3, package size).
- [ ] **Manual checks** (first check the numbers are free in every branch): **L61**, the Built-in Synth on Linux: play or bounce the demo song; try the five sounds in its window; open a song saved on the Mac with each sound, and a MIDI file with ten programs and drums. Expect: each sound is what its name says, at a usable level beside audio; nothing hangs after Stop. Live playing needs H3. **L62**, Multi-Q on Linux: a new audio track has it; its window opens under XWayland, shows and answers the mouse; save, reopen; open the song on the Mac and compare the curve.
- [ ] **Commit** `docs: the Built-in Synth and Multi-Q on Linux`, and `ci: …` for the workflow.

## Risks

- **The player lacks SoundFont modulators** as far as its docs say, so velocity and brightness follow the standard curves only. L61 is the owner's ear check; `oxisynth` is the fallback behind the same interface.
- **The font's archive** was read about, not opened. The names inside may differ: Task 2 says what must hold.
- **Multi-Q at this pin hasn't been built on Linux by us.** The project ships Linux builds of its plug-ins, but its page doesn't list Multi-Q's formats. Task 4 can start on the box today to find out early.
- **The box builds against Ubuntu 26.04's glibc.** That is fine for tests. The released plug-in is built in H6's container.

## Outcome

Filled in by the controller after the merge.
