# WAV Import on Linux Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** On Linux, WAV files at the project's sample rate import everywhere audio imports today, and hostile or unsupported files are refused with a clear message.

**Architecture:** A platform-neutral `WavReader` in `core-media` reads the header and samples with positioned reads, like `CafReader`. A `FileImporter` looks at a file's first bytes, sends it to the WAV or CAF reader, and refuses another sample rate. Off macOS, `core-ffi`'s `importer()` returns `FileImporter` instead of `CafImporter`. Everything above it (`import_reserved`, `import_checked`, relink, external edits, the AAF and DAWproject imports) stays as it is.

**Tech Stack:** Rust; `proptest` and `tempfile` (already dev-dependencies of `core-media`). No new crate.

**Spec:** `docs/superpowers/specs/2026-12-02-stems-import-design.md`, section "Comes first: WAV import on Linux".

## What was checked in the code

Every path goes through `crate::media::importer()` (`crates/core-ffi/src/media.rs:363`).

| Path on Linux | Entry | After this slice |
|---|---|---|
| Media › Import Audio, `media.import` | `session.rs` `import_audio` (:11125) | Works for a WAV at the project's rate |
| File drops | `vizdaw-app/src/drop_import.rs` `import_dropped`, then `import_audio` | Works the same; it has no extension filter. Whether the desktop delivers the drop to XWayland is still L42 |
| Relink (Locate…) and Search Folder… | `relink_media` (:12773), `search_media` (:12843), `relink.rs` | Works. Search matches a WAV by name and length; hash matching stays CAF only, because only those files have a comparable hash |
| Open in External Editor | `open_external` (:12159), `core_media::export::write_span` | Already works. **The WAV writer exists** (`PcmWriter`, `Container::Wav`: 16-bit, 24-bit, float) and writes the copy in the project's format; none is needed |
| Reload External Edit, and the watch on save | `apply_external_edit` (:12364) | Works when the editor saves a WAV at the project's rate in a depth below. Another rate gives the External Edit Failed alert and changes nothing |
| AAF import | `aaf.rs` `import_job` (:948) | WAV audio at the project's rate comes in online; before, it came in offline |
| DAWproject import and merge | `dawproject.rs` (:1236, :1731) | The same |
| Export for another DAW, then its stems back in | `import_audio` | Works. "Add the stems to this project" already used the CAF importer |
| Convert, Change Project Format | `convert_files` (:7143) | Depth changes work as before; **rate changes stay blocked (H4)** |
| Bounce or export at another rate | `bounce.rs` `same_rate` (:590) | **Stays blocked (H4)**; its message is unchanged |
| AIFF, FLAC, MP3, AAC, 8-bit and 64-bit WAV, RF64 | `importer()` | **Stay blocked**, with a message that says what is read |
| Moving media to the Trash | `retention.rs` | **Stays blocked**; a separate H4 gap |

**Linux branches in `crates/vizctl/tests/e2e_gpui.rs` that mention H4:**

| Line | Test | Change |
|---|---|---|
| 2426 | `gpui_audio_import_plays_and_reports_media`: a 48 kHz CAF into a 44.1 kHz project | Stays refused; the asserted text becomes the new rate message |
| 2578 | `gpui_relinks_imported_media` (doc comment only) | Reword the comment; the test is unchanged |
| 3042 | `gpui_exports_for_another_daw_over_the_channel`: stems back in | Branch removed; Linux runs every step |
| 4146 (branches 4161, 4227, 4360) | `record.recover` and Trash | Unchanged: the gap is the Trash, or not H4 at all |
| 7129 | `gpui_edits_a_region_through_the_stub_editor` | Branch removed; Linux runs every step |

The other `cfg` branches in that file are about fonts, plug-ins, windows and keys. They don't change. Outside the e2e, only `a_real_import_runs_as_an_import_job` (`crates/vizdaw-app/tests/jobs.rs:709`) asserts the refusal.

## Rulings

1. **The reader is our own code, not a crate** (GPL-3.0-only, as the workspace). `Cargo.lock` has no WAV crate (no `hound`, no `symphonia`). `hound` (Apache-2.0) would be compatible, but the part needed is a chunk walk plus four sample formats, with our own limits on chunks, channels and memory. The project's WAV writer and CAF reader are its own code too. The checklist names Symphonia (MPL-2.0) for H4's compressed formats; that choice stays open.
2. **1 to 64 channels.** The spec says mono and stereo. The import pipeline already splits a wider file into mono files (`import_within`), and relink and the external editor already refuse a wide file with their own messages, which need the probe to succeed. Reading wide files costs nothing and matches the Mac. 64 caps the files and memory one header can ask for.
3. **Formats:** PCM 16, 24 and 32-bit and 32-bit float, as format tag 1 or 3, or 0xFFFE (WAVE_FORMAT_EXTENSIBLE) with the PCM or float subformat. With 0xFFFE, samples are read at the container size. The valid-bits field may be 0 (read as the container size) up to the container size, and is otherwise ignored, because valid bits are left-justified.
4. **Sizes are never trusted.** The frame count is what the `data` chunk says, cut to the whole frames the file holds (`CafReader`'s rule). That also covers 0xFFFFFFFF from a program that streamed the file, and a truncated file. A `data` size of 0 is an empty file ("the file holds no audio"). The outer RIFF size is ignored.
5. **`probe` works at any rate; `decode` refuses a different one.** Search Folder… and the stems slice need the rate from the probe. The refusal is `Unsupported`, never `Refused`: `Refused` would stop a whole DAWproject or AAF import, where one offline item is right.
6. **`CafImporter` is unchanged**, message included (`tests/export.rs` and the bounce use it). `FileImporter` checks the rate before it delegates, so WAV and CAF imports give the same message.
7. **Dither is unchanged.** Importing to 16-bit dithers, as on the Mac.

## Global Constraints

- **macOS is unchanged:** `importer()` still returns `platform_macos::media::ExtAudioImporter` there, and `platform-macos` isn't touched.
- **No sample-rate conversion** (host track H4). No new dependency; `Cargo.lock` doesn't change.
- **Exact messages** (shown after `unsupported audio: `, the `Unsupported` prefix):
  - rate: `the file is {src} Hz and the project is {rate} Hz; this platform can't convert sample rates yet`
  - another kind of file: `{path}: only WAV and VizDAW CAF files can be read on this platform yet`
  - WAV refusals: `{path}: {why}`. The path matters: the DAWproject import swaps the extracted copy's path for the entry's name.
- **No brand names.** No vendor, DAW or brand names in repo or UI text: Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI. Licence notices are exempt. `WAVE_FORMAT_EXTENSIBLE` is a format constant and may be named. Docs name no desktop environment.
- **`core-media` denies** `unwrap_used`, `expect_used`, `indexing_slicing` and `panic` outside tests. Use `.get(..)` and checked or saturating arithmetic, and document every public item (`deny(missing_docs)`).
- **Fixtures are synthetic** and built in code. No audio file is committed, and never the owner's song.
- **Every cargo command runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`). macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p core-media
  ```
  - The first number is seconds: 1500 for one test target or `cargo fmt`; 3000 for a crate's full tests, the workspace clippy, and the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Run every suite in the foreground.** Never use `run_in_background` or `&` for a build or test, and never poll one.
- **Write the failing test before the code**, and see it fail for the stated reason. Tasks 3 and 5 add tests over code that already exists, and say what to expect instead.
- **Before every commit**, under the alarm, in order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - **the Linux check:** `cargo clippy -p core-media -p core-ffi -p vizdaw-app -p vizctl --tests --target x86_64-unknown-linux-gnu -- -D warnings`
  - the tests the task names

  The target is installed on this Mac; `cargo check --tests` of the first three crates for it takes about 70 s and needs no linker. If `vizctl` can't be checked that way (a C dependency), drop it from the command and say so in the report. If a warning was there before your change, report it and leave it.

  CI stops at Format. Each task passes clippy on its own and leaves the tree green on both platforms. No `#[allow(dead_code)]` waiting for a later task.
- **Running the Linux importer on the Mac** (Tasks 4 and 5). `core-ffi`'s session tests use the system importer on a Mac. To run them on the Linux one before CI does:
  1. Temporarily change the macOS arm of `importer()` to `Box::new(core_media::import::FileImporter)`.
  2. Run the tests the task names. The tests that need another rate or format fail in this mode, so name the tests and don't judge the whole suite.
  3. Put the line back, and check that `grep -c "Box::new(platform_macos::media::ExtAudioImporter)" crates/core-ffi/src/media.rs` prints 1. Never commit the change.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the 3000-second alarm.
- **Disk:** when `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Safety:** never launch the app against the real home directory (tests use `temp_home()`). No GUI or computer-use tools. Never commit `.DS_Store`, `.superpowers/`, generated FFI files or `target/`. Don't push.
- **Review pace (owner):** review loops fix only crashes, data loss and wrong overwrites. Everything else goes to the backlog.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## Review Focus

1. A metadata chunk of odd size before the audio (`LIST`, `bext`): the pad byte is skipped, so the samples aren't shifted by a byte into noise. Task 1.
2. A file whose program never patched its sizes (`data` = 0xFFFFFFFF), or a cut-off download: what is there imports, and nothing past the end is read. Task 1.
3. A name that lies (`.WAV`, a CAF called `.wav`, an MP3 called `.wav`): the content decides, and the refusal says what can be read. Task 2.
4. Several files dropped, one at another rate: that one is listed with the rate message and the others import. Task 4.
5. The external editor saves at another rate: the alert says so, and the region and its media don't change. Task 4.

## File Structure

| File | Responsibility |
|---|---|
| `crates/core-media/src/wav.rs` (create) | `WavReader`: the header, limits and sample reads |
| `crates/core-media/src/caf.rs` | `read_full` becomes `pub(crate)`; nothing else |
| `crates/core-media/src/import.rs` | `FileImporter`: picks the reader and checks the rate |
| `crates/core-media/tests/common/mod.rs` (create) | The WAV builder and the allocation counter for the two test files |
| `crates/core-media/tests/wav.rs`, `wav_fuzz.rs` (create) | Behaviour; hostile input |
| `crates/core-ffi/src/media.rs` | The one-line switch |

---

### Task 1: The WAV reader

**Files:**
- Create: `crates/core-media/src/wav.rs`, `crates/core-media/tests/common/mod.rs`, `crates/core-media/tests/wav.rs`
- Modify: `crates/core-media/src/lib.rs` (`pub mod wav;` and the module doc), `crates/core-media/src/caf.rs` (`read_full` to `pub(crate)`)

**Interfaces:**
- Consumes: `caf::read_full(&File, &mut [u8], u64) -> Result<usize, MediaError>`, `caf::{INT16_SCALE, INT24_SCALE}`.
- Produces, in `core_media::wav`:
  ```rust
  pub const MAX_CHANNELS: u16 = 64;
  /// Chunks looked at before the audio; more is refused (a file of empty chunks would take minutes).
  pub const MAX_CHUNKS: u32 = 1024;
  pub enum WavEncoding { Int16, Int24, Int32, Float32 }      // Debug, Clone, Copy, PartialEq, Eq
  impl WavEncoding { pub fn bytes(self) -> usize }
  pub struct WavInfo { pub sample_rate: u32, pub channels: u16, pub encoding: WavEncoding, pub frames: u64, pub data_offset: u64 }  // Debug, Clone, PartialEq, Eq
  pub struct WavReader { /* file, info */ }
  impl WavReader {
      pub fn open(path: &Path) -> Result<WavReader, MediaError>;
      pub fn info(&self) -> &WavInfo;
      /// As `CafReader::read`: whole interleaved frames from `start`; fewer at the end.
      pub fn read(&self, start: u64, out: &mut [f32], scratch: &mut Vec<u8>) -> Result<usize, MediaError>;
  }
  ```
- Produces, in `tests/common/mod.rs` (with `#![allow(dead_code)]`, as `core-io`'s):
  ```rust
  /// A WAV of these parts. `fmt` is the whole fmt body; `before` are chunks between it and the data; every chunk is padded to an even length.
  pub fn wav(fmt: &[u8], before: &[(&[u8; 4], &[u8])], data: &[u8]) -> Vec<u8>;
  /// A 16-byte fmt body.
  pub fn plain(tag: u16, channels: u16, rate: u32, bits: u16) -> Vec<u8>;
  /// A 40-byte 0xFFFE fmt body; `code` is the subformat's first two bytes.
  pub fn extensible(code: u16, channels: u16, rate: u32, bits: u16, valid: u16) -> Vec<u8>;
  ```

**Rules of `open`, in order:**
1. Refuse a path that isn't a regular file before opening it (a FIFO would block).
2. The first 12 bytes must be `RIFF`, any size, `WAVE`. `RF64` and `BW64` are refused with "WAV files over 4 GB (RF64) aren't read yet"; anything else with "not a WAV file".
3. Walk the chunks from byte 12, in `u64`. A chunk is an 8-byte header and its body, plus a pad byte when its size is odd. Stop at `data`. Refuse "no fmt chunk before the audio", "no data chunk" and "too many chunks" (more than `MAX_CHUNKS`).
4. Read at most 40 bytes of `fmt ` (at least 16). 0xFFFE needs all 40, and the subformat's last 14 bytes must be `00 00 00 00 10 00 80 00 00 AA 00 38 9B 71`.
5. Accept only Ruling 3's formats, else "{n}-bit WAV isn't read; use 16, 24 or 32-bit PCM or 32-bit float" for PCM and float, and "a compressed WAV (format {tag}) isn't read" for other tags. Channels 1..=64, rate 1..=768000 (`CafReader`'s limit), and block align equal to `channels × bytes`.

Int32 converts as `v as f32 / 2_147_483_648.0`; the rest convert as in `CafReader::read`. Non-finite floats are handed on: `CafWriter::write` already turns them into 0.

- [ ] **Step 1: Write the failing tests** (`tests/wav.rs`; `open(bytes)` writes a temporary file and calls `WavReader::open`; `all(&reader)` reads every sample):

```rust
#[test]
fn every_encoding_reads_its_samples() {
    // −1, 0 and +0.5, in each encoding; the same through tag 0xFFFE.
    let cases: [(u16, u16, Vec<u8>); 4] = [
        (1, 16, [-32768i16, 0, 16384].iter().flat_map(|v| v.to_le_bytes()).collect()),
        (1, 24, vec![0, 0, 0x80, 0, 0, 0, 0, 0, 0x40]),
        (1, 32, [i32::MIN, 0, 1 << 30].iter().flat_map(|v| v.to_le_bytes()).collect()),
        (3, 32, [-1.0f32, 0.0, 0.5].iter().flat_map(|v| v.to_le_bytes()).collect()),
    ];
    for (tag, bits, data) in cases {
        for fmt in [plain(tag, 1, 48_000, bits), extensible(tag, 1, 48_000, bits, bits)] {
            let r = open(&wav(&fmt, &[], &data)).unwrap();
            assert_eq!((r.info().sample_rate, r.info().channels, r.info().frames), (48_000, 1, 3));
            assert_eq!(all(&r), [-1.0, 0.0, 0.5], "tag {tag}, {bits}-bit");
        }
    }
}
```

Plus these tests, each asserting what its name says:
- `stereo_stays_interleaved`: `channels` 2 and 4 samples give 2 frames in order, and `read(1, ..)` starts at the second frame.
- `twenty_valid_bits_in_24_read_at_the_container_size`: `extensible(1, 1, 48_000, 24, 20)` opens, and the same 24-bit bytes as above give −1, 0 and 0.5.
- `an_odd_chunk_before_the_audio_is_padded` (Review Focus 1): `before` holds `(b"LIST", b"abc")`; the samples are exact.
- `a_data_size_past_the_end_is_cut_to_whole_frames` (Review Focus 2): the `data` size set to `u32::MAX`, and the file cut by one byte, each give the whole frames present.
- `what_the_reader_does_not_read_says_so`: each of these is `Err(MediaError::Unsupported(m))` with `m` containing the path and the quoted part:
  - 8-bit PCM: "8-bit WAV isn't read"; 64-bit float: "64-bit WAV isn't read"
  - tag 0x0055: "a compressed WAV"
  - 0 channels; 65 channels; rate 0; block align off by one
  - `RF64`: "over 4 GB"
  - no `fmt `; `data` before `fmt `; no `data`; a 0xFFFE `fmt ` of 16 bytes; a 0xFFFE subformat with one wrong byte
  - 1025 empty chunks: "too many chunks"
  - a folder
- `the_projects_own_wavs_read_back`: `PcmWriter` writes 16-bit, 24-bit and float stereo WAVs without dither, and each reads back exactly the samples written (values that are multiples of 1/32768).

- [ ] **Step 2: Run** `cargo test -p core-media --test wav`. Expected: it doesn't compile (`core_media::wav` is missing).
- [ ] **Step 3: Implement** `wav.rs` to the rules above.
- [ ] **Step 4: Run** `cargo test -p core-media`. Expected: PASS.
- [ ] **Step 5: Commit** `media: a WAV reader for PCM and float files`.

### Task 2: The importer that picks the reader

**Files:**
- Modify: `crates/core-media/src/import.rs`
- Test: `crates/core-media/tests/wav.rs`

**Interfaces:**
- Consumes: `WavReader` (Task 1), `CafImporter`.
- Produces, in `core_media::import`:
  ```rust
  /// Reads WAV and VizDAW CAF files at the project rate, by content, not by name: platforms without a system importer.
  pub struct FileImporter;                       // Debug, Clone, Copy, Default; impl MediaImporter
  ```
  - `probe` of a WAV gives `format_name: "WAVE"`, the file's rate, bits (16, 24 or 32), channels and frames, **at any rate**. The stems slice can use it.
  - `decode` gives the rate message (Global Constraints) when the file's rate isn't `rate`, for WAV and CAF alike. Otherwise it delivers chunks of at most `CHUNK_FRAMES` frames, checks `cancel` before each, and returns the frames delivered.

`FileImporter` refuses anything but a regular file, then looks at the first 4 bytes: `RIFF`, `RF64` or `BW64` go to `WavReader`; `caff` goes to `CafImporter`; anything else, or fewer than 4 bytes, gets the "only WAV and VizDAW CAF files" message. The WAV decode loop has the shape of `CafImporter::decode`; share one private helper if that is shorter than a second copy.

- [ ] **Step 1: Write the failing tests** (in `tests/wav.rs`, through `import_file` into a temporary package):
  - `a_wav_imports_into_the_projects_depth`: a 24-bit stereo 48 kHz WAV of 20 000 frames into an `Int24` package. One file with `channels` 2 and `length_frames` 20 000; `CafReader` gives exactly the WAV's samples.
  - `a_wide_wav_splits_into_mono_files`: 3 channels give `"x ch1"`, `"x ch2"` and `"x ch3"`, with each channel's samples.
  - `another_rate_is_refused_and_leaves_nothing`: a 44.1 kHz WAV, then a 44.1 kHz CAF, into a 48 kHz package:
    ```rust
    assert_eq!(e.to_string(), "unsupported audio: the file is 44100 Hz and the project is 48000 Hz; this platform can't convert sample rates yet");
    ```
    `Media/` and `Media/.incoming/` hold no file, and `FileImporter.probe` of the WAV still gives `sample_rate` 44100.0.
  - `the_content_decides_not_the_name` (Review Focus 3): a CAF named `a.wav` and a WAV named `b.caf` both import. A file starting `ID3` named `c.wav`, a 3-byte file and an empty file each give "only WAV and VizDAW CAF files can be read on this platform yet", with the path.
  - `a_wav_with_no_frames_holds_no_audio`: "the file holds no audio".
  - `a_set_cancel_flag_stops_the_decode`: `Err(MediaError::Cancelled)`.
- [ ] **Step 2: Run** `cargo test -p core-media --test wav`. Expected: it doesn't compile (`FileImporter` is missing).
- [ ] **Step 3: Implement** `FileImporter`.
- [ ] **Step 4: Run** `cargo test -p core-media`. Expected: PASS, with `the_caf_importer_converts_depth_but_not_rate` and `tests/export.rs` unchanged.
- [ ] **Step 5: Commit** `media: import WAV and CAF files by content without a system importer`.

### Task 3: Hostile files

The project has no libFuzzer targets. Its parsers are fuzzed with `proptest` in ordinary test files (`crates/core-io/tests/clip_fuzz.rs`, `smf_fuzz.rs`, `aaf_fuzz.rs`, `dawproject_fuzz.rs`): byte damage to valid files plus generated input, a 2 s limit per case, a counting allocator where memory matters, and `VIZDAW_FUZZ_CASES` for a long run. Follow them. These tests run on both platforms in `cargo test --workspace`.

**Files:**
- Create: `crates/core-media/tests/wav_fuzz.rs`
- Modify: `crates/core-media/tests/common/mod.rs` (copy `cases`, `CountingAlloc`, `Allocated` and `measure` from `crates/core-io/tests/common/mod.rs`, with their SAFETY comments)

- [ ] **Step 1: Write the tests.** `check(bytes)` writes the bytes to a temporary file, then runs `FileImporter.probe` and `.decode` at 48 000 Hz inside `measure`. It asserts:
  - both end within 2 s in total, with no panic;
  - the result is `Ok`, or `Err(MediaError::Unsupported(_) | MediaError::NotCaf(_))`;
  - when `decode` is `Ok(n)`: the sink's samples are `n × channels`, `n` equals the probe's `frames`, and `n × channels × 2 ≤ bytes.len()` (no audio is made up);
  - the peak allocation is at most 16 MiB (64 channels × 8192 frames needs about 4 MiB).

  Properties, each with `cases(256)`:
  - `damaged_wavs_read_or_are_refused`: a valid WAV (each encoding, plain and 0xFFFE, 1, 2 and 64 channels, with and without an odd `LIST` chunk, at 48 kHz, 100 frames) with 1 to 8 `Damage` edits, copying `clip_fuzz.rs`'s enum, strategy and `apply`.
  - `random_headers_read_or_are_refused`: `RIFF....WAVE`, then 0 to 20 chunks. Each has a kind from `fmt `, `data`, `LIST` and random, a size field from the true size, 0, 1, `u32::MAX` and random, and a body of up to 64 bytes.

  Plain tests:
  - `a_gigabyte_of_empty_chunks_is_refused_at_once`: a sparse file (`File::set_len(1 << 30)`) that starts `RIFF....WAVE`. Its zero bytes read as empty chunks. It is refused within 2 s.
  - `a_header_promising_4_gb_allocates_nothing_for_it`: a `data` size of `u32::MAX` over 100 bytes; the peak stays under 16 MiB.
- [ ] **Step 2: Run** `cargo test -p core-media --test wav_fuzz`. Expected: PASS, because Task 1's limits are in place. To show that the tests bite, raise `MAX_CHUNKS` to `u32::MAX` locally and see the empty-chunk test fail, then put it back.
- [ ] **Step 3: One long run:** `VIZDAW_FUZZ_CASES=20000 cargo test -p core-media --test wav_fuzz` under the 3000-second alarm. Fix whatever it finds in `wav.rs`, and commit the `.proptest-regressions` file if there is one.
- [ ] **Step 4: Commit** `media: fuzz the WAV reader`.

### Task 4: Linux uses it

The switch and the tests that assert the old refusal go in one commit, so Linux CI is never red between tasks.

**Files:**
- Modify: `crates/core-ffi/src/media.rs` (`importer()` and its doc), `crates/vizdaw-app/tests/jobs.rs`, `crates/vizctl/tests/e2e_gpui.rs`, `crates/core-ffi/tests/media_pool.rs`, `crates/core-ffi/tests/external.rs`

**Interfaces:**
- Consumes: `core_media::import::FileImporter` (Task 2).

- [ ] **Step 1: Write the failing tests.**
  - `jobs.rs`: delete the `cfg!(target_os = "linux")` branch of `a_real_import_runs_as_an_import_job`, so both platforms run the rest. Give `write_wav` a `rate: u32` parameter (byte rate `rate * 2`) and pass 48 000.
  - `jobs.rs`, new (Review Focus 4), with `#[cfg(not(target_os = "macos"))]`: `a_wav_at_another_rate_is_listed_and_the_rest_import`. Import `[slow.wav at 44 100, tone.wav at 48 000]` in one job. `r.created.len() == 1`, and one problem starts `"slow.wav: "` and contains `"the file is 44100 Hz and the project is 48000 Hz"`.
  - `media_pool.rs`, new, on both platforms: `a_wav_at_the_project_rate_relinks`. Take the `cfg` off the `wav` helpers at :33-39. Use `saved_demo_with` (4800 frames), then `relink_media(id, <9600-frame stereo 48 kHz WAV>)`. `j.created == vec![id]`; the row is 48 000 Hz, 9600 frames, `offline: None`. A 4-channel WAV then gives a problem containing "two channels", and `media_files` is as before that call.
  - `external.rs`, new (Review Focus 5), with `#[cfg(not(target_os = "macos"))]`: `an_edit_saved_at_another_rate_changes_nothing`. Modelled on `an_unreadable_or_wide_edit_changes_nothing`, with a 44.1 kHz stereo WAV as the save. The job is `Failed` with a message containing `"the file is 44100 Hz"`. The region, undo label and `cafs(&pkg)` are unchanged. Take the `cfg` off the helpers it needs (`wav_at`, `replace_with_wav`).
- [ ] **Step 2: See them fail for the right reason.** A Mac can't fail these as it stands, because `importer()` is the system one. So temporarily make `importer()`'s macOS arm `Box::new(CafImporter)` and change the two `not(target_os = "macos")` gates to nothing. Run `cargo test -p vizdaw-app --test jobs a_` and the named tests of `media_pool` and `external`. Expected: FAIL with "not a VizDAW CAF file". The second and third files need `cargo test -p core-ffi --test <name>`.
- [ ] **Step 3: Switch.** The `#[cfg(not(target_os = "macos"))]` arm becomes `Box::new(core_media::import::FileImporter)` (the full path: a `use` would be unused on macOS), and the doc becomes "The platform importer: ExtAudioFile on macOS; WAV and VizDAW CAF at the project rate elsewhere." Change the temporary macOS arm to `FileImporter` and run the same tests. Expected: PASS. Then put the macOS arm and both gates back, do the `grep -c` check, and run the files once more on the system importer.
- [ ] **Step 4: The e2e** (the second table in "What was checked in the code"):
  - :2426: assert `e.message.contains("the file is 48000 Hz and the project is 44100 Hz")`. The comment keeps H4 as the answer for the resampler only.
  - :2578: the doc comment says the fixtures are CAF files, which import at the project's rate on every platform.
  - :3042: delete the Linux branch and un-nest its `else` body. :7129: delete the Linux block. Reword both tests' doc comments (:7067 mentions gap H4).
- [ ] **Step 5: Run on the Mac** the three changed e2e tests, each by name: `gpui_audio_import_plays_and_reports_media`, `gpui_exports_for_another_daw_over_the_channel` and `gpui_edits_a_region_through_the_stub_editor`. Run the last two again with the temporary `FileImporter` arm (rebuild `vizdaw-gpui`), then restore it and check with `grep -c`. Expected: PASS both ways. On Linux they run first in the PR's CI.
- [ ] **Step 6: Commit** `linux: import WAV files at the project's sample rate`.

### Task 5: Run the WAV-only Mac tests on Linux

These tests are `#[cfg(target_os = "macos")]` only because they decode a WAV. Every one works at 48 kHz.

**Files (tests only):**

| File | Take the gate off | Keep it |
|---|---|---|
| `crates/core-ffi/tests/external.rs` | The helpers and imports at :34, :296, :317, :323, :996; the blocks at :668 and :756; the tests at :968, :1001, :1045, :1090, :1144, :1179 | :914 `a_shorter_mono_edit_relinks_the_region` (44.1 kHz), plus any import only it uses; :701 and :744 (case-insensitive volumes) |
| `crates/core-ffi/tests/aaf.rs` | Every gate (:18 to :1241) | None |
| `crates/core-ffi/tests/dawproject.rs` | The block at :1322 in the round-trip test | :1516 to :1631 (8 kHz 8-bit WAV, FLAC); :1740 (AU state) |
| `crates/core-ffi/tests/dawproject_merge.rs` | Every gate (:322, :346, :350, :366, :529, :667, :1251) | None |

The gates in `format.rs`, `regions.rs`, `crossfades.rs`, `for_daw.rs` and `bounce.rs`, and the three tests at :300, :493 and :616 in `media_pool.rs`, need a rate change. They stay for H4.

- [ ] **Step 1: Remove the gates** and their "macOS only: importing a WAV…" comments, and fix the module docs (`external.rs` "Applying an edit imports a WAV: those tests are macOS only"; `aaf.rs` "Tests marked macOS…"). The gates that stay say "needs a rate change" or "needs a format only the system importer reads". Line numbers are from before Task 4; go by the names.
- [ ] **Step 2: Compile for Linux** with the Global Constraints' Linux check. It catches an unused import or helper.
- [ ] **Step 3: Run the four files twice on the Mac**: on the system importer, then with the temporary `FileImporter` arm. In the second run, the tests whose gates stay may fail on the Mac (the rate, 8-bit and FLAC ones); every ungated test must pass. A failure there is a bug in Tasks 1 or 2, so fix it there with a `core-media` test first. Restore the arm and do the `grep -c` check.
- [ ] **Step 4: Commit** `tests: run the WAV import, AAF, DAWproject and external editor tests on Linux`.

### Task 6: The docs

**Files:** `README.md`, `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `docs/testing/manual-checks.md`, `docs/feature-backlog.md`. Go by row name if the line numbers have moved. Edit only what is named.

- [ ] **Step 1: README.md:64:** the last sentence becomes "On Linux, WAV files import at the project's sample rate; other sample rates and other formats (AIFF, FLAC, MP3) come with host track H4."
- [ ] **Step 2: Checklist.**
  - `region.open_external`, `region.reload_external`, "External sample editor (plan 5f-3)" and `edits_a_region_through_the_stub_editor` (:123, :124, :518, :558): drop "the save is refused on Linux until H4, and the e2e asserts the refusal"; in its place write "a save at another sample rate is refused until H4".
  - `audio_import_plays_and_reports_media` (:547): unchanged; a 44.1 kHz project still refuses the 48 kHz file.
  - `exports_for_another_daw_over_the_channel` (:569): drop "Linux: the WAV stems' re-import refused until H4".
  - The gap row "Media import on Linux" (:602): the gap becomes "Media import on Linux reads WAV (16, 24, 32-bit and float) and VizDAW CAF at the project's sample rate only: another rate answers `failed` with "… this platform can't convert sample rates yet", another format "… only WAV and VizDAW CAF files can be read on this platform yet"". The answer becomes "Host track H4: a resampler, and the other formats (Symphonia)".
  - Leave the Trash rows alone (:309, :443, :549, :604). New CI run numbers are the controller's to add after CI.
- [ ] **Step 3: Manual checks.**
  - L38 (:112): "until host track H4 brings … lands as an import" becomes "a save as WAV at the project's sample rate lands as one External Edit step; one at another rate shows "External Edit Failed" with both rates and changes nothing".
  - Add **L49**. It was free on 2026-12-02 in every local and remote branch; L48 is slice 10q's. Check again with `grep -n "| L49 " docs/testing/manual-checks.md` and, for the other slices' branches, `git grep -n "L49\b" slice-10q slice-stems -- docs`. If it is taken, use the next free number and say so.
    - **Do:** WAV import on Linux (XWayland), in a 48 kHz project: Import Audio with a 16-bit, a 24-bit and a 32-bit float WAV written by other programs, at least one of them 24-bit; play each. Drop two WAVs on the arrangement, one at 44.1 kHz. Import an MP3 and an AIFF. Move a media file away, then Locate… a WAV of it. Region › Open in External Editor, save, and Reload External Edit.
    - **Expect:** each WAV plays at the right pitch and level with no noise. The 44.1 kHz file is listed with both rates and the other one imports. The MP3 and AIFF are refused with "only WAV and VizDAW CAF files can be read on this platform yet". The relink is online. The saved edit plays as one "External Edit" step.
    - Status: open.
- [ ] **Step 4: Backlog:** add two rows.
  - "WAV kinds Linux doesn't read": 8-bit and 64-bit WAV, RF64/BW64 over 4 GB, and compressed WAV are refused by `core_media::wav`. RF64 is the likely one for long recordings. H4's decoder may cover them all.
  - "Linux import: rates and formats (H4)": a resampler for import, format change and bounce, plus AIFF, FLAC, MP3 and AAC. When it lands, the rate gates in `core-ffi/tests` (`format.rs`, `regions.rs`, `crossfades.rs`, `for_daw.rs`, `bounce.rs`, `media_pool.rs`, `external.rs`) come off, and the :2426 e2e branch goes.
- [ ] **Step 5: Check** that `grep -rn "H4" README.md docs/testing docs/feature-backlog.md docs/superpowers/specs crates --include='*.md' --include='*.rs'` shows no line that still says WAV import waits for H4. The only lines left name the resampler, other formats or the Trash.
- [ ] **Step 6: Commit** `docs: WAV import on Linux`.

## Not in this slice

- Sample-rate conversion, AIFF and compressed formats, and the Linux Trash (H4).
- RF64, 8-bit and 64-bit WAV (backlog).
- Any change to the file picker's list of audio types (`panels.rs:58`): it stays the same on both platforms, and the refusal explains itself.
- Import Stems Folder (its own slice, which builds on `FileImporter.probe`).
