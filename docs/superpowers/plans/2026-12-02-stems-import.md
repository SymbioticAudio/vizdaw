# Import Stems Folder Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** File › Import Stems Folder… turns a folder of WAV stems and MIDI files into a new project with named, paired tracks, a grid that follows the song and the first downbeat on a bar line. Co-Producer can then give the MIDI tracks software instruments.

**Architecture:**
- **Pure parts in `core-io/src/stems/`:** `folder.rs` (names, pairs, order), `grid.rs` (which tempo map, smoothing, the shift, the meter) and `downbeat.rs` (the guess). No session, no audio, no UI.
- **`core-ffi/src/stems.rs`** reads a folder for the sheet (`stems_info`) and runs the one import job. The job converts the audio with the AAF import's converter, then the session applies everything in one scratch history that replaces the empty project's. `midi_in::apply` is not used: only `midi_in::parse_file` is.
- **The app** follows Import AAF's new-project path: an off-thread read, a sheet, and a project made by the store that closes by itself if its import fails or is cancelled.
- **Co-Producer** gets `track.set_instrument`, built by `mixer_chores::commands_for`, and one more recipe. A recipe is already both a `recipes` entry and an MCP prompt.

**Tech Stack:** Rust 2024, GPUI at the existing pin, `core-media`, `core-model`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-12-02-stems-import-design.md`. It is binding, and every task's implementer reads it. Its "Comes first: WAV import on Linux" section is **not** in this plan: the `slice-wav` branch builds it.

**Builder facts, checked at a824e17e:**

| Fact | Where |
|---|---|
| `midi_in::apply` gives each channel a destination, a new Built-in Synth if none matches | `core-io/src/midi_in.rs:342-383` |
| its new-project path refuses a document with any track | `:296` |
| `landing` snaps an off-bar start back to the bar | `:610-631` |
| a tempo map's first point must be at tick 0; a meter change must be on a bar line | `core-model/src/tempo.rs:98`, `meter.rs:101` |
| `lane.set_output` is for audio tracks only | `vizdaw-app/src/track_routing.rs:216` |
| `track.new_plugin_instrument` always makes a track, and `builds` leaves it out, so it is not previewable | `core-ffi/src/mixer_chores.rs:298` |
| `LaneCmd::SetDest` exists; no registry command sets a MIDI track's destination | `core-model/src/command/lane.rs:302`, `core-control/src/registry.rs` |
| **the change list has no text for a track's destination or mute**, so a preview would show only "Strip … added", which asks nothing | `core-model/src/diff.rs:205-249`, `core-ffi/src/co_producer.rs:502` |

## Global Constraints

- **Licence rule.** Do not read, list or search any source of the owner's stem-import scripts. They are a separate checkout under `~/workspace`, so stay inside this worktree and never search `~/workspace` as a whole. Do not ask another agent about them. Build from the spec and this plan only. No source is copied or ported.
- **No brand names.** No service, DAW, plug-in or vendor name in code, comments, tests, fixtures, UI, docs or commit messages. "MIDI", "WAV", "General MIDI" and the existing DAWproject/AAF format names are fine.
- **Fixtures are synthetic.** Tests generate their WAV and MIDI files in a temp folder. The song is "Test Song". The owner's song, its name and its data are never committed.
- **Originals are never written, moved or deleted.** The import reads them and copies into the project.
- **The WAV reader has landed first.** Merge `next` with `slice-wav` in it before Task 4. Use `media::importer()` and the `MediaImporter` trait (`probe`, `decode`) as they are. Do not add or change a reader here. If `slice-wav` has not landed, Tasks 1-3, 8 and 9 can go ahead; Task 4 waits.
- **Words.** The UI says "track", never "lane". Strings are plain. Use `…` (U+2026) in the menu title, as the other items do.
- **Linux.** Everything runs on macOS and Linux. CI runs the GPUI tests and the e2e on Linux, window 1152×720, offline audio backend. Every new test must pass there. GPUI tests press `secondary-` keys.
- **Every cargo command runs under a process-group alarm**, with `export PATH="$HOME/.cargo/bin:$PATH"`. macOS has no `timeout`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p core-io
  ```
  - 1500 seconds for one test target or `fmt`; 3000 for a crate's tests, workspace clippy, or the e2e build and run.
  - Exit 142 is a hang to diagnose, never a pass, and never a reason to rerun it longer. Leave nothing running. Never kill a process you did not start.
- **Suites run in the foreground.** Never use `run_in_background` or `&` for a build or test, and never poll one.
- **Failing test first.** Each task writes its tests and sees them fail for the stated reason before any production code.
- **Before every commit**, under the alarm: `cargo fmt --all -- --check`, `cargo clippy --workspace --all-targets -- -D warnings`, then the task's tests. Each task passes clippy on its own (no `#[allow(dead_code)]`; make an item `pub` or add it in the task that uses it) and leaves the tree green.
- **Disk:** under 20 GB free (`df -h .`), run `cargo clean -p vizdaw-gpui -p vizdaw-app` first.
- **Safety:** never launch the app against the real home directory (tests use `temp_home()`). No GUI or computer-use tools. Never commit `.DS_Store`, `.superpowers/`, generated FFI files or `target/`.
- **No per-frame writes or session reads.** Rendering only reads app state.
- **Colours come from theme tokens.** `no_source_file_keeps_a_colour_literal` stays green.
- **Shared files:** other slices are in flight. Keep edits to `core-control/src/registry.rs`, `vizdaw-gpui/src/{menus,control}.rs`, `core-ffi/src/session.rs`, `e2e_gpui.rs` and the docs small and additive. Where a test pins a count (the registry's is 238 today), add to the number that is there.
- **Review pace (the owner's rule):** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case becomes a `docs/feature-backlog.md` row, not a task.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Review Focus

1. **A part-way failure** (a damaged WAV, a full disk, a cancel during the third file): nothing is left in the project or its `Media/`, and the made project closes. Tests: `cancel_at_every_stage_leaves_nothing`, `a_damaged_wav_fails_the_whole_import` (Task 5); `a_cancelled_import_closes_the_made_project` (Task 6).
2. **An approval that asks nothing.** Giving a composer's MIDI track an instrument always shows "instrument none → …" and waits for a yes. Test: `the_preview_asks_about_the_composers_track` (Task 8).
3. **A folder that is not a small export** (a home folder, a link to a parent, thousands of files): the read is bounded, follows no links, and can be cancelled. Tests: `links_are_not_followed`, `a_huge_folder_is_refused` (Task 1).
4. **The folder changes between the sheet and Import.** The job reads it again and fails if an included track is gone; it never imports a wrong pairing. Test: `a_track_gone_since_the_sheet_fails` (Task 5).
5. **Hostile or empty MIDI** (no notes, no tempo, a tempo change at every tick, a file that won't parse): no panic. A file that can't be read is a warning, not a lost import. Tests: `odd_maps_never_panic` (Task 2), `a_bad_midi_file_is_a_warning` (Task 4).

---

### Task 1: Read the folder and group the files

**Files:**
- Create: `crates/core-io/src/stems/mod.rs`, `crates/core-io/src/stems/folder.rs`
- Modify: `crates/core-io/src/lib.rs` (`pub mod stems;`)
- Test: `crates/core-io/tests/stems_folder.rs`

**Interfaces (produces, all `pub`):**
```rust
/// In the spec's track order; `Ord` is that order.
pub enum Role { Vocals, BackingVocals, Drums, Percussion, Bass, Guitar, Keyboards,
                Synths, Strings, Brass, Other, Fx, FullMix }
pub struct FoundFiles { pub audio: Vec<PathBuf>, pub midi: Vec<PathBuf>, pub skipped: Vec<String> }
pub struct StemGroup { pub name: String, pub role: Role, pub audio: Option<PathBuf>, pub midi: Option<PathBuf> }
pub struct StemsFolder { pub song: String, pub groups: Vec<StemGroup>, pub skipped: Vec<String> }
pub fn list(root: &Path, cancel: &AtomicBool) -> Result<FoundFiles, IoError>;
pub fn group(folder_name: &str, files: FoundFiles) -> StemsFolder;   // pure
pub fn read(root: &Path, cancel: &AtomicBool) -> Result<StemsFolder, IoError>;
pub fn role_of(instrument: &str) -> Role;
pub const NO_STEMS: &str = "There are no stems in this folder.";
pub const TOO_MANY: &str = "This folder holds too many files.";
```

**Rules:**
- `list`: audio is `.wav` at the top level only. MIDI is `.mid` or `.midi` at any depth to 8. Extensions ignore case. Stop with `TOO_MANY` after 10 000 entries, or with more than 256 audio or 256 MIDI files. Paths are sorted by name, ignoring case.
- `list` skips, and names in `skipped` (relative paths): hidden files and folders, links, `.wav` files in subfolders, other audio (`aif aiff aifc caf flac m4a mp3 aac ogg opus wma`), folders named `output`, `outputs`, `out`, `export`, `exports` or `rendered` (any case), and folders whose name has an extension (project packages). Other files are ignored without a mention. (Ruling 1.)
- **Names.** The stem is the file name without its extension.
  - `Song (Instrument)`: the last bracketed part is the instrument, the text before it the song.
  - `N Instrument`: digits, then one or more of space, `.`, `-`, `_`, then the instrument. `0` is the full mix.
  - Anything else: the whole stem is the instrument.
- **Song:** the commonest bracketed song (the first on a tie); else the `0` file's label when it isn't just "Full Mix", "Mix" or "Master"; else `folder_name`.
- **Full mix:** `N` = 0, or an instrument equal to the song's name, or an unbracketed name equal to it. Its group is named "Full Mix".
- **Pairs:** compare instruments lower-cased, with `_`, `-` and runs of spaces as one space. Repeats pair in order: the second audio with the second MIDI file. A repeat's name gets " 2", " 3"; names in `groups` are unique ignoring case. An unpaired file keeps its group.
- **Order:** by `Role`, then by file name. `FullMix` is last.
- `role_of` looks at whole-word starts, in this order: backing/background/harmony/choir → BackingVocals; vocal/vox/voice → Vocals; perc → Percussion; drum/kick/snare/cymbal/hat → Drums; bass → Bass; guitar/gtr → Guitar; key/piano/organ → Keyboards; synth/pad/arp/lead → Synths; string/violin/viola/cello → Strings; brass/horn/trumpet/trombone/sax → Brass; fx/sfx/effect → Fx; else Other.

- [ ] **Step 1: Write the failing tests.** `stems_folder.rs` has a helper that makes a temp folder of empty files by relative name.

```rust
#[test] fn bracketed_names_pair_and_sort() {
    // "Test Song (FX).wav/.mid", "(Bass)", "(Vocals)", "(Backing Vocals)", "(Drums)"
    assert_eq!(f.song, "Test Song");
    assert_eq!(names(&f), ["Vocals", "Backing Vocals", "Drums", "Bass", "FX"]);
    assert!(f.groups.iter().all(|g| g.audio.is_some() && g.midi.is_some()));
}
#[test] fn numbered_names_put_the_full_mix_last() {
    // "0 Test Song.wav", "1 Vocals.wav", "2 Drums.wav", "MIDI/2 Drums.mid"
    assert_eq!(f.song, "Test Song");
    assert_eq!(names(&f), ["Vocals", "Drums", "Full Mix"]);
    assert_eq!(f.groups[2].role, Role::FullMix);
    assert!(f.groups[0].midi.is_none() && f.groups[1].midi.is_some());
}
#[test] fn the_songs_own_name_is_the_full_mix() { /* "Test Song.wav" beside "Test Song (Bass).wav" */ }
#[test] fn midi_without_audio_keeps_its_group() { /* audio None, midi Some */ }
#[test] fn repeats_keep_every_file() {
    // "Test Song (Synth).wav" and "Other Song (Synth).wav"
    assert_eq!(names(&f), ["Synth", "Synth 2"]);
}
#[test] fn skipped_things_are_named() {
    // ".hidden.wav", "mix.mp3", "output/Bass.mid", "Old.vizdaw/a.mid", "sub/Bass.wav"
    // each is in f.skipped and none is in a group
}
#[test] fn links_are_not_followed() { /* a link to the parent folder and to a WAV: both skipped */ }
#[test] fn a_huge_folder_is_refused() { /* 257 WAVs: Err(Refused(TOO_MANY)) */ }
#[test] fn an_empty_folder_is_refused() { /* Err(Refused(NO_STEMS)) */ }
#[test] fn roles() {
    assert_eq!(role_of("Bass Drum"), Role::Drums);
    assert_eq!(role_of("Synth Bass"), Role::Bass);
    assert_eq!(role_of("Monkeys"), Role::Other);
}
```
- [ ] **Step 2: Run** `cargo test -p core-io --test stems_folder`. Expected: FAIL to compile (no `stems`).
- [ ] **Step 3: Implement** the interface and rules. `read` is `list`, then `group`, then the `NO_STEMS` check.
- [ ] **Step 4: Run** it again. Expected: PASS.
- [ ] **Step 5: Commit** `feat(io): read and group a stems folder`.

### Task 2: The grid

**Files:**
- Create: `crates/core-io/src/stems/grid.rs`
- Modify: `crates/core-io/src/stems/mod.rs`
- Test: `crates/core-io/tests/stems_grid.rs`

**Interfaces:**
- Consumes: `Role`; `core_model::{tempo::{TempoMap, TempoPoint, Bpm}, meter::{Meter, MeterMap}, time::{PPQ, Tick}}`.
- Produces:
```rust
pub const GRID_LIMIT: f64 = 0.010;          // seconds, the spec's limit
pub const FIT_LIMIT: f64 = 0.008;           // what the fit aims for; the rest is BPM rounding
pub const MAX_BEATS: usize = 100_000;
pub struct MapOf<'a> { pub role: Role, pub tempo: Option<&'a TempoMap> }   // None: the file gave no tempo
/// The index of the file whose map is used, and those that differ. None: no file has a tempo.
pub fn choose(maps: &[MapOf]) -> Option<(usize, Vec<usize>)>;
/// Seconds of beats 0..=n, from tick 0, where n is the first beat at or after `end`.
pub fn beat_times(map: &TempoMap, beat_ticks: i64, end: Tick) -> Vec<f64>;
pub struct Grid { pub tempo: TempoMap, pub low: f64, pub high: f64 }
/// `raw` smoothed and moved later by `shift` beats.
pub fn smooth(raw: &TempoMap, beat_ticks: i64, end: Tick, shift: u32) -> Grid;
/// The largest |smoothed − raw| over every beat, with the audio starting at beat `shift`.
pub fn max_error(raw: &TempoMap, grid: &TempoMap, beat_ticks: i64, end: Tick, shift: u32) -> f64;
/// Beats to move the song by so `downbeat` (from 0) is on a bar line: (−downbeat) mod beats per bar.
pub fn shift_for(downbeat: u32, meter: Meter) -> u32;
/// `map` moved by `shift` beats; and how many later changes had to go (off a bar line).
pub fn shift_meter(map: &MeterMap, shift: u32) -> (MeterMap, u32);
```

**The rules the signatures don't settle:**
- `choose`: maps are the same when equal point for point. If all tempo-giving files agree, use the first. Else the drums' map, else the commonest (the first on a tie). A file with no tempo, when another has one, counts as differing.
- `smooth`, on `t = beat_times(...)`. From knot `a`, take the furthest beat `b` whose chord passes within `FIT_LIMIT` of every beat between. Keep the running smoothed time `s`, so rounding never adds up:
  ```
  a = 0; s = 0
  while a < n:
      lo, hi = -inf, inf; best = a + 1
      for b in a+1..=n:
          slope = (t[b] - t[a]) / (b - a)
          if lo <= slope <= hi: best = b
          lo = max(lo, (t[b] - FIT_LIMIT - t[a]) / (b - a))
          hi = min(hi, (t[b] + FIT_LIMIT - t[a]) / (b - a))
          if lo > hi: break
      bpm = quarter-note tempo of (t[best] - s) over (best - a) beats, to 1/1000 BPM
      point at tick (a + shift) * beat_ticks; s += that segment's time at the rounded bpm; a = best
  ```
  So an outlier first beat becomes its own one-beat point and nothing after it moves. The audio still starts at the first note's tick 0, moved by `shift` beats.
- With `shift > 0`, the lead-in (tick 0 to the audio's start) uses the first segment of two beats or more, else the first segment. `low` and `high` come from the same segments, so an outlier is not in the shown range.
- If `max_error` of the result is over `GRID_LIMIT`, or `n > MAX_BEATS`, use the raw map moved by `shift` beats with the same lead-in. It is exact.
- `shift_for`: 0-3 in 4/4; in another meter, 0 to one less than its beats in a bar (Ruling 2).
- `shift_meter`: the first meter starts at tick 0. A later change moves by `shift` beats and is kept only if it is still on a bar line.

- [ ] **Step 1: Write the failing tests.** The helper `per_beat(bpms: &[f64]) -> TempoMap` puts one point per quarter note.

```rust
fn song() -> Vec<f64> {          // like the measured sample: 399 beats, an outlier first
    let mut v = vec![151.3];
    v.extend((1..399).map(|i| 132.8 + 2.1 * i as f64 / 398.0 + if i % 2 == 0 { 0.4 } else { -0.4 }));
    v
}
#[test] fn smoothing_stays_within_ten_ms_at_every_beat() {
    for shift in 0..4 {
        let raw = per_beat(&song());
        let g = smooth(&raw, PPQ, Tick(399 * PPQ), shift);
        // Measured here from tick_to_seconds, not by the code under test.
        for i in 0..=399i64 {
            let at = |b: i64| g.tempo.tick_to_seconds(Tick((b + i64::from(shift)) * PPQ));
            let err = (at(i) - at(0) - raw.tick_to_seconds(Tick(i * PPQ))).abs();
            assert!(err <= 0.010, "shift {shift} beat {i}: {err}");
        }
        assert!(g.tempo.points().len() <= 12, "{}", g.tempo.points().len());
        assert!(g.low > 132.0 && g.high < 135.6, "{} {}", g.low, g.high);
    }
}
#[test] fn an_outlier_first_beat_moves_nothing_after_it() {
    let mut v = vec![133.0; 200]; v[0] = 151.3;
    let g = smooth(&per_beat(&v), PPQ, Tick(200 * PPQ), 3);
    // the lead-in, the outlier, the rest
    assert_eq!(ticks(&g.tempo), [0, 3 * PPQ, 4 * PPQ]);
    assert_eq!(bpms(&g.tempo), [133_000, 151_300, 133_000]);
}
#[test] fn a_steady_map_is_one_point() { /* 120 BPM, shift 2: one point at 0 */ }
#[test] fn a_wild_map_still_holds_the_limit() { /* 60 and 200 BPM alternating, 300 beats: max_error <= GRID_LIMIT */ }
#[test] fn a_long_song_does_not_drift() { /* 4 000 beats at 133.337: every beat within 0.010 */ }
#[test] fn odd_maps_never_panic() { /* end 0, one point, a point per tick for 5 000 ticks, 20 000 beats */ }
#[test] fn choosing_a_map() {
    // all equal → (0, []); drums differ → drums, others listed; no drums → the commonest;
    // one file with no tempo → listed; none with a tempo → None
}
#[test] fn the_shift_puts_the_downbeat_on_a_bar() {
    assert_eq!(shift_for(17, FOUR_FOUR), 3);
    for d in 0..8 { assert_eq!((d + shift_for(d, FOUR_FOUR)) % 4, 0); }
    assert_eq!(shift_for(1, THREE_FOUR), 2);
}
#[test] fn a_meter_change_off_the_bar_goes() { /* 4/4 then 3/4 at bar 3: shift 0 keeps it, shift 1 drops it and counts 1 */ }
```
- [ ] **Step 2: Run** `cargo test -p core-io --test stems_grid`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Use `TempoMap::clock()` for many times; `tick_to_seconds` walks every point.
- [ ] **Step 4: Run** it. Expected: PASS.
- [ ] **Step 5: Commit** `feat(io): the stems import's tempo map`.

### Task 3: The downbeat guess

**Files:**
- Create: `crates/core-io/src/stems/downbeat.rs`
- Modify: `crates/core-io/src/stems/mod.rs`
- Test: `crates/core-io/tests/stems_downbeat.rs`

**Interfaces:**
- Produces: `pub struct Onset { pub beat: f64, pub pitch: u8, pub beats: f64 }` and `pub fn guess(drums: &[Onset], bass: &[Onset], beats_per_bar: u32) -> u32` (the first downbeat, in beats from 0).

**Scoring.** Only onsets within 1/8 beat of a beat count, each for phase `nearest beat mod beats_per_bar`:
- Drums, by General MIDI note: crash (49, 57) +2, kick (35, 36) +1, snare (38, 40) −1.
- Bass: +1, plus `min(beats, 4) / 2`, plus 1 when its pitch differs from the bass note before it.
- The highest phase wins, the lowest on a tie. The answer is the first beat of that phase at or after the first onset (drums and bass, rounded to its beat). With no onset, 0.

- [ ] **Step 1: Write the failing tests:**

```rust
/// From beat `first`: kick on 1 and 3, snare on 2 and 4, a new one-bar bass note on each 1.
fn groove(first: u32, bars: u32) -> (Vec<Onset>, Vec<Onset>) { … }
#[test] fn finds_a_downbeat_at_any_phase() {
    for first in [0, 1, 2, 3, 17] {
        let (d, b) = groove(first, 16);
        assert_eq!(guess(&d, &b, 4), first);
    }
}
#[test] fn bass_alone_and_drums_with_a_crash_are_enough() { … }
#[test] fn a_pickup_kick_does_not_win() { /* groove(17), plus one kick at beat 16: 17 */ }
#[test] fn no_notes_is_beat_zero() { assert_eq!(guess(&[], &[], 4), 0); }
#[test] fn three_four() { /* bass on every third beat from 2: 2 */ }
```
- [ ] **Step 2: Run** `cargo test -p core-io --test stems_downbeat`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** Non-finite beats and `beats_per_bar` 0 must not panic.
- [ ] **Step 4: Run** it. Expected: PASS.
- [ ] **Step 5: Commit** `feat(io): guess a stems folder's first downbeat`.

### Task 4: What the sheet is told

**Files:**
- Create: `crates/core-ffi/src/stems.rs`
- Modify: `crates/core-ffi/src/lib.rs` (the module, the exports, `stems_info` beside `aaf_info`); `crates/core-ffi/src/media.rs` (`pub const IMPORTER_RESAMPLES: bool = cfg!(target_os = "macos");` beside `importer()`); `crates/core-io/src/dawproject/package.rs` (`majority_rate` becomes `pub`)
- Test: `crates/core-ffi/tests/stems.rs` (with the folder generator)

**Interfaces:**
- Consumes: Tasks 1-3; `media::importer().probe`; `midi_in::parse_file` with `ImportOptions { split_channels: Some(false), mpe: false }`.
- Produces (`uniffi::Record`s, as `AafInfoRow` is):
```rust
pub struct StemTrackRow { pub name: String, pub audio: bool, pub midi: bool,
                          pub problem: Option<String> }   // can't be imported
pub struct StemsInfoRow {
    pub song: String, pub sample_rate: u32, pub tracks: Vec<StemTrackRow>,
    pub tempo_low: Option<f64>, pub tempo_high: Option<f64>,   // None: the user types a tempo
    pub downbeat: u32, pub beat_seconds: Vec<f64>,             // each beat's time in the audio
    pub warnings: Vec<String>,
}
pub fn stems_info(path: String) -> Result<StemsInfoRow, VizError>;
// crate-internal, for Task 5's job too:
pub(crate) struct ReadStems { folder: StemsFolder, midi: BTreeMap<usize, MidiImport>,
    probes: BTreeMap<usize, SourceInfo>, map: Option<usize>, downbeat: u32, meter: MeterMap,
    end: Tick, rate: u32, warnings: Vec<String> }
pub(crate) fn read_stems(path: &Path, cancel: &AtomicBool) -> Result<ReadStems, IoError>;
```
  `midi` and `probes` are keyed by group index.

**Rules:**
- **Rate:** `majority_rate` of the WAVs; 48 000 with none. `end` is the later of the last MIDI event's end and the longest WAV's end on the chosen map.
- **Meter:** the chosen map's file's, 4/4 unless it states another. A pickup bar is not read as one: use the meter at its end (`start_offset`) from tick 0, and take the pickup's end as the downbeat guess.
- **The guess** uses the Drums and Percussion groups as drums and the Bass groups as bass. With no tempo, the guess is 0 and `beat_seconds` is empty.
- **Problems** (Import can't include the track): a WAV that can't be probed (its own sentence), one with more than two channels, and, when `!IMPORTER_RESAMPLES`, one at another rate than the project's.
- **Warnings,** in this order, each naming the file or track:
  - a WAV at another rate that will be converted;
  - "The audio files differ in length, from 3:20 to 3:23." (frames at one rate; any difference);
  - "Bass: its MIDI has another tempo map, so its notes may not line up.";
  - a MIDI file that can't be read: its track keeps its audio. A group with nothing left becomes a problem row.
- `stems_info` refuses a relative path and a path that is not a folder, in `file_path`'s style.

- [ ] **Step 1: Write the failing tests.** The file has a generator, `stems_folder(dir, &StemsSpec)`. It writes 16-bit stereo PCM WAVs (by hand, header plus a click at each beat) and SMFs with `core_io::smf::write`. The spec sets the names, rate, frames, tempo points, downbeat and which files are missing. `test_song(dir)` is the standard one: Vocals, Drums, Bass and Guitar, paired, 48 kHz, 64 beats, an outlier first beat, the downbeat at beat 1.

```rust
#[test] fn a_paired_folder_is_described() {
    assert_eq!((i.song.as_str(), i.sample_rate, i.downbeat), ("Test Song", 48_000, 1));
    assert_eq!(i.tracks.len(), 4);
    assert!(i.warnings.is_empty() && i.tempo_low.is_some());
    assert_eq!(i.beat_seconds[0], 0.0);
}
#[test] fn no_midi_asks_for_a_tempo() { /* tempo None, beat_seconds empty, 4 tracks */ }
#[test] fn midi_without_a_tempo_asks_for_one() { … }
#[test] fn mismatched_lengths_and_maps_warn() { … }
#[test] fn another_rate_warns_or_is_refused() {
    // one 44.1 kHz WAV of four: a warning if IMPORTER_RESAMPLES, else that row's problem
}
#[test] fn a_bad_midi_file_is_a_warning() { … }
#[test] fn hostile_paths() { /* relative, a file, a missing folder, a NUL: Model errors, no panic */ }
```
- [ ] **Step 2: Run** `cargo test -p core-ffi --test stems`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** it, then `cargo test -p core-io`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ffi): describe a stems folder`.

### Task 5: The import job

**Files:**
- Modify: `crates/core-ffi/src/stems.rs`, `jobs.rs` (`JobKindRow::ImportStems`, `Work::ImportStems { files, result: Result<Box<StemsImported>, String> }`), `tracks.rs` (`new_output_path` becomes `pub(crate)`), `session.rs`, `lib.rs`
- Modify, for the new kind's exhaustive matches only: `crates/vizdaw-app/src/{jobs,for_daw}.rs`, `crates/vizdaw-gpui/src/control/files.rs`. Wherever `ImportAaf` is listed, list `ImportStems` too (also the two job lists and `discard` in `session.rs`). Texts: "Importing Stems…", "Stems Import Failed".
- Test: `crates/core-ffi/tests/stems.rs` (append)

**Interfaces:**
- Consumes: `read_stems`, `grid::{smooth, shift_for, shift_meter}`, `dawproject::{read_and_convert, ImportJob, ImportFiles, Stop}`, `remove_job_media`.
- Produces:
```rust
pub struct StemsImportRequestRow {
    pub path: String,
    pub downbeat: Option<u32>,       // None: the guess
    pub tempo: Option<f64>,          // needed, and only taken, when the MIDI gives none
    pub leave_out: Vec<String>,      // StemTrackRow names
}
impl Session { pub fn import_stems(&self, req: StemsImportRequestRow) -> Result<u64, VizError> }
pub const TEMPO_NEEDED: &str = "The MIDI gives no tempo. Type one from 5 to 999 BPM.";
pub const TEMPO_GIVEN: &str = "The MIDI gives the tempo.";
pub const DOWNBEAT_RANGE: &str = "The downbeat is not a beat of this song.";
```

**The job:** `import_stems` checks as `import_aaf` with `new_project` does (Busy rules, a project with no tracks, path text). Nothing is read before the job. The job reads the folder again, checks the request, and converts the included audio through `read_and_convert` with a small `AudioPackage` over the folder (`AudioSource::External`, its size from the probes). A file that comes back offline **fails the job**, naming it: a stems import has no offline media. The job returns everything it converted, so `remove_job_media` can clear it on a failure or cancel. Test hook: `debug_stems_cancel_at`, as `debug_aaf_cancel_at`: 5 read, 7 the first file converted, 8 planned.

**Applying** (`apply_stems_import`, a copy of `apply_aaf_import`'s new-project half, one transaction "Import Stems", nothing left to undo). `s` is the shift in ticks:
1. The sequence is renamed to the song. Its tempo and meter are the grid's. With a typed tempo: one point, 4/4 unless the MIDI states a meter, and `s = 0`.
2. Per included group, in order: an audio lane named for the group with its own output path (`new_output_path`), the media item, and one whole-file region at tick `s`. Directly below it, a MIDI lane named "‹group› MIDI", every event of the file at its own tick plus `s`.
3. All of a file's MIDI tracks go on the one lane. Only `tick` changes in an event: durations, pitches and spacing stay as parsed. An event past the end of the timeline is listed as left out. A MIDI file with no events still gets its lane. No destination is made, and no drum lane.
4. **Mutes (the spec's rules, Ruling 3):** audio lanes unmuted; the full mix's lanes muted; MIDI lanes have no destination and are muted, so one given an instrument later, by any route, starts muted. Nothing else sets a mute, and no strip is muted.
5. If the last event starts at or after the sequence's length, lock its length as the DAWproject import does (`core-io/src/dawproject/import/apply.rs:20-57`).
6. The report: `Note` per warning; `LeftOut` per skipped file, unticked track, marker set and dropped meter change; `Changed` for "Moved later by N beats so the first downbeat is on a bar line"; plus each MIDI file's own report. Fill `Summary` as the AAF import does.

- [ ] **Step 1: Write the failing tests:**

```rust
#[test] fn the_folder_becomes_a_project() {
    // lanes: Vocals, Vocals MIDI, Drums, Drums MIDI, Bass, Bass MIDI, Guitar, Guitar MIDI
    // one region per audio lane, all at 3 * PPQ (downbeat 1); no undo label; no instruments
    // each MIDI note's tick == the file's tick + 3 * PPQ, and its duration is unchanged
}
#[test] fn the_first_downbeat_is_on_a_bar_line() {
    // for downbeat in 0..4: meter.tick_to_bbu(tick of that beat) has beat 1
}
#[test] fn the_grid_holds_ten_ms_in_the_project() { /* Task 2's loop on the project's own map */ }
#[test] fn mutes_follow_the_rules() {
    // audio: false; MIDI: true with midi_dest None; with a full mix, it is last and muted
}
#[test] fn missing_files_still_make_tracks() { /* audio only, MIDI only */ }
#[test] fn a_typed_tempo_starts_at_bar_one() { /* 120.0: regions at 0, one point */ }
#[test] fn the_request_is_checked() { /* TEMPO_NEEDED, TEMPO_GIVEN, 4.9, NaN, DOWNBEAT_RANGE: Failed */ }
#[test] fn leave_out_leaves_out() { … }
#[test] fn a_track_gone_since_the_sheet_fails() { /* a leave_out name, or a problem row, not in the folder */ }
#[test] fn cancel_at_every_stage_leaves_nothing() {
    // stages 5, 7, 8: Cancelled, no lanes, media_files(root) empty, and the originals byte-identical
}
#[test] fn a_damaged_wav_fails_the_whole_import() { /* damaged after its header: Failed, names it, nothing left */ }
#[test] fn not_enough_space_refuses() { /* through `dawproject_free`, as aaf.rs does */ }
#[test] fn a_project_with_tracks_is_refused() { … }
```
- [ ] **Step 2: Run** `cargo test -p core-ffi --test stems`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p core-ffi`, then `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(ffi): import a stems folder as a new project`.

### Task 6: The app model

**Files:**
- Create: `crates/vizdaw-app/src/stems.rs`
- Modify: `crates/vizdaw-app/src/{lib,session,testing,jobs,panels}.rs`, `crates/vizdaw-app/src/store.rs`, `crates/vizdaw-app/src/store/opening.rs`
- Test: `crates/vizdaw-app/tests/stems.rs`

**Interfaces:**
- Produces:
  - `DocSession::import_stems` and `CoreCalls::stems_info`, with `FakeSession` and `FakeCore` support as AAF has; `FileJob::ImportStems(StemsImportRequestRow)`; `panels::STEMS_FOLDER` (a `folder` panel, row "21", prompt "Import", message "Choose a folder of stems.", no new folders). It stays out of `ALL`, which `tests/panels.rs` pins to the retired app's panels.
  - `pub struct StemsSheet` with `path()`, `info()`, `shown()`, `downbeat: u32`, `tempo_text: String`, `left_out: BTreeSet<String>`, and:
    - `tempo_label() -> Option<String>`: "follows the song (132.8-134.9)", or "follows the song (120.0)" when both ends print the same;
    - `bar_label() -> String`: "7.6 s", from `beat_seconds[downbeat]`;
    - `move_downbeat(by: i32)`: held to the song's beats;
    - `can_import() -> bool`: at least one ticked track, no ticked track with a problem, and a tempo of 5 to 999 when one is needed. `tempo_text` starts empty, and import waits for it;
    - `request() -> StemsImportRequestRow`.
  - `DocumentStore::{stems(), edit_stems(f), hide_stems(), begin_stems_import(path), start_stems_import() -> Option<DocId>, import_stems_into_new_project(req, rate) -> Result<(DocId, u64), ControlError>}`.
- The sheet's state is the store's, not a document's, because the import never touches an open project. A newer read replaces an older one by generation, as AAF's does. `start_stems_import` uses `import_for_open` at the info's rate, so a failed or cancelled import closes the project it made.
- `poll_jobs`' `opens` list gains `ImportStems`. The report then shows on the new project through the existing code.

- [ ] **Step 1: Write the failing tests** (fakes only, no real session):

```rust
#[test] fn the_sheet_starts_at_the_guess() { /* bar_label "7.6 s", tempo_label, all ticked */ }
#[test] fn the_beat_buttons_stop_at_the_ends() { … }
#[test] fn a_needed_tempo_holds_import_back() { /* "", "4", "abc", "1000": false; "133.5": true, in request() */ }
#[test] fn a_problem_row_holds_import_back_until_it_is_unticked() { … }
#[test] fn only_the_newest_read_lands() { … }
#[test] fn cancel_changes_nothing() { /* hide_stems: no project made, no session call */ }
#[test] fn import_makes_a_project_at_the_stems_rate() { … }
#[test] fn a_cancelled_import_closes_the_made_project() { /* take_closed names it; no alert */ }
#[test] fn a_failed_import_closes_it_and_alerts() { /* "Import Failed" */ }
#[test] fn the_report_shows_on_the_new_project() { … }
```
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test stems`. Expected: FAIL to compile.
- [ ] **Step 3: Implement** (strings as `pub const`s in `stems.rs`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(app): the Import Stems Folder model`.

### Task 7: The sheet

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/stems.rs`
- Modify: `crates/vizdaw-gpui/src/sheets/mod.rs`, `crates/vizdaw-gpui/src/alerts.rs` (`present`, in both its halves)
- Test: `crates/vizdaw-gpui/tests/stems.rs`

**Interfaces:**
- Consumes: Task 6; `Sheet`, `SheetDialog`, `file_panels::choose`.
- Produces: `pub fn choose_import(cx: &mut App)` (the panel, then `begin_stems_import`) and `pub fn present(cx: &mut App, free: impl Fn(AnyWindowHandle, &mut App) -> bool)`.

**The sheet**, as the spec draws it: the title "Import Stems Folder", then `Song`, `Tempo` (the label, or a "BPM" field when the MIDI gives none), `Bar 1` with `◀ beat`, the time and `beat ▶` (a dimmed "start of the audio" with no tempo), and one tick box per track reading "audio + MIDI", "audio" or "MIDI". Then each problem and warning, and `[Cancel] [Import]`.
- The track list scrolls, so 30 tracks fit 1152×720 with the buttons in view.
- Escape is Cancel and Return is Import, as in the other sheets. Keys typed in the tempo field stay in it.
- It shows on the front free document window, else in a `SheetDialog`, as File › New's panel does (`file_menu.rs`, `ask_format`). Under the control channel nothing shows, and a sheet that is up goes.
- Import closes the sheet and shows the new project's window. The job's progress and Cancel are that window's existing jobs banner.

- [ ] **Step 1: Write the failing tests** (the `FakePanels` pattern of `tests/aaf.rs`):

```rust
the_panel_then_the_sheet                 // row "21"; the tree has "Test Song", "7.6 s", four tick boxes
the_beat_buttons_move_the_bar            // a press of "beat ▶" changes the time
a_tempo_field_shows_when_the_midi_has_none
warnings_and_problems_are_listed         // Import is disabled with a problem
cancel_and_escape_change_nothing
import_opens_the_new_projects_window     // the fake's request has the moved downbeat
with_no_window_it_is_a_dialog_of_its_own
thirty_tracks_fit_the_ci_window          // 1152×720: the Import button's frame is inside
nothing_shows_under_the_channel
```
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test stems`. Expected: FAIL to compile.
- [ ] **Step 3: Implement**, taking the fields and tick boxes from `sheets/aaf.rs`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(gpui): the Import Stems Folder sheet`.

### Task 8: `track.set_instrument`

**Files:**
- Modify: `crates/core-model/src/diff.rs`; `crates/core-control/src/{registry,co_producer}.rs`; `crates/core-ffi/src/{mixer_chores,tracks}.rs`, `crates/core-ffi/src/session/co_producer_mixer.rs`; `crates/vizdaw-app/src/{commands.rs,mixer/commands.rs}`; the command list in `crates/vizdaw-gpui/src/control.rs:1967`
- Test: `crates/core-model/tests/diff.rs`, `crates/core-control/tests/{commands,co_producer}.rs`, `crates/core-ffi/tests/mixer_chores.rs`, `crates/vizdaw-app/tests/mixer_commands.rs`, `crates/vizdaw-gpui/tests/co_producer_channel.rs`

**Interfaces (produces):**
- Registry: `track.set_instrument`, menu "Track", title "Set Track Instrument", key-only, `Class::Change`. Params `seq`, `lane` (both required, so a plan always names its target) and `plugin` (text, required, the same help as `track.new_plugin_instrument`). It joins `MIXER_IDS` before `track.new_plugin_instrument`, and `PREVIEWABLE`. `mixer_rules` lets its `plugin` be `built-in-synth`.
- `commands_for` builds, in order: `RoutingCmd::AddDestination` (a plug-in named by `dest_name`; for `built-in-synth` the first existing Built-in Synth, else a new one, as `synth_dest` does), `LaneCmd::SetDest { dest: Some(DestId(doc.counters().dest)) }` (the ID trick `mixer.new_bus` uses), and `LaneCmd::SetFlags { mute: Some(true), solo: None, arm: None }`. So `preview_items`, `run_mixer` and the apply all take the same path, in one undo step named by the title.
- Refusals, from the document, before anything is built: an unknown track; an audio track ("Audio tracks play no instrument."); a track that already has a destination, of any kind ("‹track› already has an instrument or a MIDI destination."; swapping stays a backlog item). While recording: `records_busy`, in `run_mixer` for this id.
- `diff.rs`: a track's item also says "instrument none → ‹name›" (or "‹a› → ‹b›", or "→ none") and "muted" or "unmuted". Neither takes Co-Producer's work away. The item's own flag then makes a composer's track ask, and one Co-Producer made not ask, by the existing rule.
- It never touches the audio stem's track, a strip's mute, or any other track.

- [ ] **Step 1: Write the failing tests:**

```rust
// core-model
a_tracks_instrument_and_mute_are_listed   // "instrument none → Keys, muted"
// core-control
set_instrument_is_a_previewable_change    // class, PREVIEWABLE, needs seq, lane and plugin; run on the
                                          // Co-Producer socket is not_allowed, preview is admitted
// core-ffi/tests/mixer_chores.rs, with its fake PluginLookup
set_instrument_is_one_step_and_mutes      // one undo label "Set Track Instrument"; undo restores
                                          // dest None and the old mute; its neighbours are equal
an_already_muted_track_stays_muted
it_refuses_audio_tracks_and_tracks_with_a_destination
the_preview_asks_about_the_composers_track // the track's item has composers_work == true, and
                                           // preview changes nothing in the session
the_apply_matches_the_preview             // two commands in one plan: two tracks, two destinations
recording_is_busy
// vizdaw-app, vizdaw-gpui
the_command_runs_over_run_mixer           // status is the title; an open gesture is unavailable
a_plan_waits_for_the_approval_sheet       // the co_producer_channel pattern for mixer.add_insert
```
- [ ] **Step 2: Run** each test target. Expected: FAIL (unknown command, missing text).
- [ ] **Step 3: Implement.** Update the pinned lists (the 13 `MIXER_IDS`, the registry count and its message, `CHANGE`, the previewable count). Fix existing diff tests only where they now correctly list a destination or mute.
- [ ] **Step 4: Run** `cargo test -p core-model -p core-control -p core-ffi -p vizdaw-app`, then `cargo test -p vizdaw-gpui -p vizdaw-mcp`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: Co-Producer can give a MIDI track an instrument`.

### Task 9: The Co-Producer prompt

**Files:**
- Modify: `crates/vizdaw-mcp/src/recipes.rs`; `crates/vizdaw-mcp/src/tools.rs:617` (the `recipes` description gains "synths for imported stems")
- Test: `recipes.rs` tests, `crates/vizdaw-mcp/tests/server.rs`

- [ ] **Step 1: Write the failing tests:** `RECIPES.len()` is 8; `stems_synths` begins with `BEGIN` and ends with `END`; it is in `recipes`, `prompts/list` and `prompts/get`, and takes no argument; its text names `track.set_instrument` and says the composer unmutes. Update the pinned list and description in `server.rs`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-mcp`. Expected: FAIL.
- [ ] **Step 3: Add the recipe** before `coaching`. Name `stems_synths`, title "Choose software synths for imported stems", with these steps:
  - `BEGIN`
  - "Read show_tracks and find the MIDI tracks with no destination; their names say the instrument."
  - "Read list_plugins for instruments and choose one per track by name; search the web with your own tools if unsure which fit. Use built-in-synth where none fits."
  - "Tell the composer the list, such as \"Bass MIDI to this synth\", and drop any track they want to leave as it is."
  - "Plan one track.set_instrument per track in one change: the composer sees the list and says yes."
  - "Each of those MIDI tracks stays muted and its audio stem is left as it was. Tell the composer to unmute the MIDI track and mute the stem to hear the synth; do not change a mute yourself."
  - "Never write or change notes."
  - `END`

  If `show_tracks` (`tools.rs:1108`) does not show a track's destination, add it to its text and `structuredContent` from `state.get document`'s `destination`, with a test.
- [ ] **Step 4: Run** `cargo test -p vizdaw-mcp`. Expected: PASS.
- [ ] **Step 5: Commit** `feat(mcp): a recipe for synths on imported stems`.

### Task 10: The command and its menu item

**Files:**
- Modify: `crates/core-control/src/registry.rs`; `crates/vizdaw-app/src/{commands,interchange_commands}.rs`; `crates/vizdaw-gpui/src/{menus,file_menu}.rs`, `crates/vizdaw-gpui/src/control/files.rs`
- Test: `crates/core-control/tests/{commands,co_producer}.rs`, `crates/vizdaw-app/tests/interchange_commands.rs`, `crates/vizdaw-gpui/tests/{menus,control_files,stems}.rs`

**Interfaces (produces):**
- Registry: `file.import_stems`, menu "File", title "Import Stems Folder…", a document command like `file.import_aaf`, with the "Open" dialog (`always: true`, answered by `path`). Its class stays `Refused`, as `file.import_aaf`'s is: it writes notes, and Co-Producer writes none. Params, all optional:
  - `path` (`File`): "The folder of stems (answers the Open dialog)."
  - `downbeat` (`Int` 0 to 100 000): "The beat, from 0 at the start of the audio, to put on a bar line (default: the guess)."
  - `tempo` (`Text`, checked by `registry::decimal` from 5 to 999): "The tempo in BPM, when the MIDI files give none."
  - `leave_out` (`Text`): "Tracks to leave out, by name, comma-separated."
- `interchange_commands::IMPORT_STEMS` and `InterchangeRequest::StemsIntoNewProject(StemsImportRequestRow)`. The channel reads `stems_info` off the UI thread, then runs `import_stems_into_new_project`, and the reply is the job's, with the report and the new window. It is the AAF path with `Then::Stems`. It refuses before making a project: an unreadable folder, an included track with a problem, a missing or unwanted `tempo`, and a `leave_out` name that isn't there. No sheet or panel opens on the channel.
- Menu: the item sits after "Import Project", always enabled, in `APP_FILE_COMMANDS`. It calls `sheets::stems::choose_import`. It is in `FILE_COMMANDS`, `file_enabled`'s always-on arm, `DOC_IDS` and `ic::IDS`.

- [ ] **Step 1: Write the failing tests:**

```rust
import_stems_checks_its_params            // relative path, downbeat -1, tempo "1e3": invalid_params; no path: dialog_required "Open"
co_producer_cannot_import_stems           // not listed; run and preview are refused
the_file_menu_has_import_stems            // its place, and enabled with no document
the_menu_item_opens_the_folder_panel
the_channel_imports_into_a_new_project    // reply: doc, window, report; the fake got the request
a_refusal_makes_no_project                // a problem row; no tempo
a_cancelled_channel_import_leaves_no_project
```
- [ ] **Step 2: Run** the named targets. Expected: FAIL (unknown command).
- [ ] **Step 3: Implement**, and update the pinned menus, `DOC_IDS` and registry counts.
- [ ] **Step 4: Run** `cargo test -p core-control -p vizdaw-app -p vizdaw-mcp`, then `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `feat: File › Import Stems Folder… and its command`.

### Task 11: The end-to-end test

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (append the test and its folder generator)

- [ ] **Step 1: Write** `gpui_imports_a_stems_folder`, ignored like the others ("needs a window server and VIZDAW_E2E_APP"). In `temp_home()` it generates "Test Song": Vocals, Drums and Bass WAVs (48 kHz, 16-bit, 32 beats) with per-beat-tempo MIDI whose downbeat is beat 1, and one `mix.mp3` of junk. Use `core_io::smf::write`, with `core-io` as a new dev-dependency of `vizctl`. Then:
  - No `path`: `dialog_required`, and no new window (`window_numbers`).
  - With `path`: a new `doc` and `window`; the report names `mix.mp3`.
  - `state.get document`: the lanes in order are Vocals, Vocals MIDI, Drums, Drums MIDI, Bass, Bass MIDI; the audio lanes have `mute` false and one region; the MIDI lanes have `mute` true, `destination` null and `events` > 0; `undo` is null.
  - `track.set_instrument` with `built-in-synth` on Bass MIDI: `undo` is "Set Track Instrument", it has a destination and `mute` stays true, and Bass's `mute` is still false. `edit.undo` puts `destination` back to null.
  - `transport.play_stop` twice, with no alert.
  - The source folder's files are byte-identical at the end.
- [ ] **Step 2: Run** it on the Mac: `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact gpui_imports_a_stems_folder`. Expected: PASS. If it fails for an app reason, fix the app with a test that fails first. It must also pass on Linux CI.
- [ ] **Step 3: Commit** `e2e: import a stems folder`.

### Task 12: Manual checks and docs

**Files:** `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, `README.md`, this plan's Outcome.

- [ ] **Step 1: Manual checks.** M43 and L50 were free on every branch when this was written (M42, L48 and L49 belong to others). Check again: `grep -n "| M43 \|| L50 " docs/testing/manual-checks.md` prints nothing.
  - **M43 (Mac):** File › Import Stems Folder…, with your own sample export.
    - Check the sheet's song, tempo range, `Bar 1` time and tracks. Move the beat both ways and back, then Import.
    - Play with the click at the start, the middle and the end, and compare with your scripts' version.
    - Cancel an import half-way. Import a folder with no MIDI, and one with a track unticked.
    - Ask Co-Producer for synths, say yes, then unmute one MIDI track and mute its stem. Undo.

    Expected: the click sits on the drums throughout and the first downbeat is on a bar line. Audio plays and MIDI is silent until you unmute it. Cancel leaves no project window. The originals are unchanged. One yes covers the whole list, one Undo takes it back, and no other mute changes.
  - **L50 (Linux):** the same folder: the folder chooser, the sheet at 1152×720, the import, the click against the drums, and a folder with one WAV at another rate. Expected: as M43. The other-rate file is refused in the sheet, Import stays off until it is unticked, and nothing is imported before that.
- [ ] **Step 2: README:** add "Import Stems Folder" (WAV and MIDI stems as a new project) to the import list.
- [ ] **Step 3: Backlog:** keep the "Section markers" row. Add rows for:
  - swapping the plug-in of an existing instrument (if there is none yet);
  - the downbeat guess without drums or bass, and from audio;
  - several MIDI tracks of one file kept as separate tracks;
  - MIDI markers in a stems folder;
  - "Import Stems Folder: review leftovers" (the minors from review).
- [ ] **Step 4: Fill the Outcome** below (tasks, commit range, controller rulings and their cost if wrong).
- [ ] **Step 5: Commit** `docs: stems import checks, README and backlog`.

## Not in this slice

The spec's non-goals (section markers, clean-up, tempo or beats from audio, note correction, a nudge control, re-timing a file with another map), ZIP files, importing into an open song, sample-rate conversion on Linux, the WAV reader, and swapping an instrument's plug-in.

## Rulings made while planning

1. **"Output folders"** are not named in the spec. They are subfolders called output, outputs, out, export, exports or rendered, and any folder whose name has an extension (a project package). `.midi` is read as `.mid`. Files other than audio and MIDI are not listed.
2. **The shift is 0-3 beats in 4/4**, and 0 to one less than the bar's beats in another meter. The song moves by putting the audio and the notes at that beat, with silence before them, so bar 1 is still tick 0. A later meter change that lands off a bar line is dropped and listed.
3. **MIDI tracks are imported muted.** The spec says they are silent because they have no destination, and that one "later given" a softsynth "starts muted". The inspector can give one too. Muting at import is the only way to meet that by every route while "nothing else changes a mute" and "approving a synth leaves the MIDI track … as [it was]" also hold. `track.set_instrument` mutes as well, for a MIDI track from elsewhere.
4. **An outlier first beat keeps its own tempo point.** Dropping it would move every later beat by about 50 ms or break the 10 ms limit at beat 0 or 1.
5. **A MIDI file becomes one track**, "‹instrument› MIDI", whatever tracks it holds inside. No drum lane is set up.
6. **Each stem gets its own output and mixer strip**, as a new audio track does, so the song can be mixed and re-recorded.
7. **A WAV that fails to convert fails the import.** A problem the sheet can see blocks Import until that track is unticked.
8. **The sheet belongs to the app, not a document,** and opens with no project open. The command still names a target window on the channel, as `file.import_aaf` does, and Co-Producer can't run it.
9. **`track.set_instrument` refuses a track that has any destination,** so it never replaces the user's choice. `built-in-synth` reuses the song's Built-in Synth, as New Instrument Track does.
10. **MIDI with no tempo plays its ticks at the typed tempo.** No note is re-timed, as the spec says.

## Controller decisions

- Ruling 1: confirm the folder names that count as output folders.
- Ruling 3: confirm MIDI tracks import muted, not only silent.

## Outcome

Eleven implementation tasks plus this docs task (0b1d3a46 plan commit; implementation e857aa12..023f04ba, then this docs commit). `next` was merged in at 290c6be4, 953daba9 and e9985524, the last before this task. Tasks 1, 2, 4-8 and 10 had a review by a subagent. Task 1 had one fix round (8fbb1afc). The other reviews found nothing Critical or Important, and the minors worth doing went into the next task's first commit: 1343320b, 8386d421, cee4276e, 68334901, d68c9573. The controller read the diffs of Tasks 3, 9 and 11.

**The two controller decisions:**

- **Ruling 1** (the folder names that count as output folders): accepted by the controller as the plan lists them. Finding F11 narrowed the other half: a folder is a project package only if its extension has two or more characters, starts with a letter and has no space. Cost if wrong: one constant and one predicate.
- **Ruling 3** (MIDI tracks import muted, not only silent): accepted by the controller, and the owner was told. **It is still an open question to the owner**, who has not confirmed it. Until then a MIDI track given a synth by any route stays silent until the user unmutes it. Cost if wrong: one flag.

**The other controller rulings, with their cost if wrong:**

1. The preflight's findings F1-F15 and F18-F21 override the plan's text. Cost: rework in the named task. The ones that changed what was built:
   - F1: the request carries the tracks as the sheet saw them, and the job fails if any of them changed. Cost: one field.
   - F4: the AAF, DAWproject and stems imports share helpers in `session.rs` instead of copies. Cost: a small refactor of two working imports.
   - F9: a WAV with no audio is a problem in the sheet. Cost: one condition.
   - F10: `leave_out` takes the longest known track name between commas. Cost: one parse function.
   - F12: `show_tracks` gives each track's destination. No cost was stated.
   - F14: the parity checklist has a row for each of the two new commands. Cost: two rows.
   - F21: the sheet's read can't be cancelled, and the folder's MIDI files share one size limit. Cost: one constant.
2. F16: no action. `track.set_instrument` mutes a track the user had unmuted, and the preview says so. Cost: one command in the list.
3. F17: the owner's song title stays where it already is (owner: "leave the title"), and nothing new names it. Cost: a one-line doc edit.
4. A WAV that fails to convert fails the whole import (the plan's Ruling 7). Cost: one bad file blocks the rest until its track is unticked.
5. Task 4: the length warning allows 0.1 s of difference, and a folder's MIDI files share 1,000,000 events. Cost: two constants and their tests.
6. Task 5: any file with the same tempo map may give the meter. Files that disagree get a warning, and the file whose map is used wins if it states one. Cost: one rule.
7. Task 6: a made project the user has already edited stays open when its import fails or is cancelled. Cost: one condition. A moved downbeat is kept on a new read only when the beats are the same. Cost: one condition and a test.
8. Task 7: on Linux, OK on "Import Failed", or a cancel, quits the app when no other window is open. Cost: a backlog row.
9. The review findings ruled worth fixing at once, though Minor: Task 1's pairing and numbered names (a few lines of naming rules) and Task 7's cut-off problem sentence (one call).

**Found on the way and fixed:** Cancel and Import in the Import AAF sheet took no mouse clicks, only Esc and Return (2fa3a7f3). A long error line in five sheets did not wrap (68334901).

**Final review (50ad2c94..8783ef87):** nothing Critical, one Important and six Minors. The Important is fixed in 98f292ef: the downbeat guess counts in the first meter only, so after a bar of another length it could move the song and drop the meter changes the MIDI states. Ruling: with no pickup, a meter map that later changes to another meter gives beat 0, and any other map leaves the guess as it was. The user can still move the beat, and Ruling 2 stands. Cost if wrong: one condition in `read_with` (`core-ffi/src/stems.rs`) and its test. The Minors have backlog rows.

**Also changed:** a change that was only a track's instrument or mute used to read "The song: other changes" in undo previews and the song's notes. It is now the track's own line. Redo of a Co-Producer step that also changed one of them now asks.

**Not run or not verified:**

- **Linux:** nothing of this slice has run there. Clippy was run for the Linux target for the core crates and `vizdaw-app` up to Task 5, never for `vizdaw-gpui`. The checklist's Linux cells wait for the CI run.
- **By hand:** nobody has used the sheet, or the import, on a screen; its layout was checked by frames in tests. Nobody has tried it with the owner's export. So the downbeat guess and the grid on a real song are unproven: M43 and L50 are open.
- **The merged tree (e9985524):** fmt and workspace clippy are clean, and the suites of `core-control`, `vizdaw-app` and `vizdaw-mcp` (2358 passed), `vizdaw-gpui` (1381) and `core-ffi` and `core-io` (2209, 8 ignored) have no failure, on macOS, with the one code change of this task (the `leave_out` help text). The other crates' suites were not run on it. The two new e2e tests passed on macOS before the merge (023f04ba). The full e2e suite was not run in this task. The controller ran it on the Mac afterwards: 82 of 82 passed at 8783ef87, before the final review's fix. After the fix, the two stems e2e tests and the suites of `core-io`, `core-ffi` and `vizdaw-app` passed on macOS, and so did the `stems` and `control_files` tests of `vizdaw-gpui`. The controller then ran the full e2e suite again at 7b89800e: 82 of 82 passed.
- **The Co-Producer path with a real agent** (the `stems_synths` recipe read and followed): not tried. The command is covered by the core, app and GPUI tests and the e2e, where it runs straight from the channel, with no approval sheet.
- **The accuracy of the grid:** the 10 ms limit held in the reviewer's 20,000 random maps and 3,200 song-like ones (worst 9.995 ms). Meters in x/2 are the known exception (backlog).

**Left out, with backlog rows:** section markers, MIDI markers, several MIDI tracks of one file, a better downbeat guess, meters and keys in the rarer cases, the tempo map of long songs, swapping an instrument's plug-in, a Built-in Synth per track, the Linux quit, the final review's five new rows (tempo maps of different lengths, files exported again while the sheet is open, the file's MIDI channel, closing during an import and edits during one), the wrong `state.get document` warning and the `show_tracks` page. The other minors are in "Import Stems Folder: review leftovers".
