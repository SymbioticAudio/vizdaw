# Host Track H4: Rates and Formats on Linux Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Linux converts sample rates on import, format change and bounce, and reads AIFF, FLAC, MP3 and AAC, plus the WAV kinds it refuses today.

**Architecture:** Everything is pure Rust in `core-media` and sits behind `FileImporter`, so it builds and tests on both platforms. `FileImporter` picks a reader by content, decodes at the file's own rate, and puts a streaming resampler in front of the sink when the rates differ. Import, relink, external edits, format change, bounce, AAF, DAWproject and stems already go through `core_ffi::media::importer()`, so they change only by losing their Linux refusals. macOS keeps the system importer.

**Tech Stack:** Rust 2024. New crates in `core-media`: `rubato` `=5.1.0` and `symphonia` `=0.6.1`. Dev: `proptest`, `tempfile` (present).

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` (§2a, §10); the "Linux gaps" row "Media import on Linux" in `2026-11-22-parity-checklist.md`; backlog rows "WAV kinds Linux doesn't read" and "Linux import: rates and formats (H4)".

**Order:** first of the three slices H4, H5, H6. It needs nothing from H3, and H3 needs nothing from it. The Trash half of old gap H4 is slice 10r's Task 13, not here.

## Crates compared (checked on the web, 2026-12-03)

| Need | Candidate | Facts | Verdict |
|---|---|---|---|
| Resampler | `rubato` 5.1.0 | MIT OR Apache-2.0, needs rustc 1.87, about 10 small dependencies ([Cargo.toml](https://docs.rs/crate/rubato/latest/source/Cargo.toml)). SIMD is chosen at run time, with a scalar fallback ([README](https://docs.rs/crate/rubato/latest)) | **Chosen** |
| | Our own windowed sinc | No dependency and the same bits on every CPU, but the quality is ours to prove | Fallback if a Task 2 limit can't be met |
| | libsamplerate or soxr bindings | C code, so a C toolchain and another notice; no pure-Rust Mac build | Rejected, not researched further |
| Decoder | `symphonia` 0.6.1 | MPL-2.0, rustc 1.85, "100% safe Rust". FLAC, MP3, AIFF and ALAC are rated Great or Excellent and gapless; **AAC is AAC-LC only, and neither AAC nor MP4 is gapless** ([README](https://docs.rs/crate/symphonia/latest/source/README.md)) | **Chosen** |
| | One crate per format | Four licences and four APIs | Rejected |

- **Licences.** The FSF calls MIT and Apache-2.0 compatible with GPLv3, and MPL-2.0 compatible through its section 3.3 unless a file opts out with the "Incompatible With Secondary Licenses" notice ([FSF list](https://www.gnu.org/licenses/license-list.html)). Task 4 greps for that notice.
- **MP4 delay.** Symphonia's MP4 reader doesn't apply edit lists ("TODO: Support edits", [demuxer.rs](https://docs.rs/crate/symphonia-format-isomp4/latest/source/src/demuxer.rs)), so an AAC file would land 20 to 50 ms late. Task 5 fixes that.
- **Hostile files.** 0.6.1 fixed many panics and hardened the demuxers against huge allocations ([releases](https://github.com/pdeljanov/Symphonia/releases)). Task 4 still guards against both.

## Rulings

1. **macOS keeps the system importer.** The two platforms give files of the same length (±1 frame) that sound the same, not the same bytes. *If wrong:* a one-line switch to `FileImporter` on macOS.
2. **How stable results are.**
   - Same build and machine: identical bytes, whatever the chunk sizes.
   - No rate change: bit-exact for integer PCM and FLAC, on both platforms.
   - Converted audio on another CPU: SIMD paths differ, so each sample may differ by at most 2⁻²⁰ (−120 dBFS). Nothing compares hashes of converted audio between machines: the content hash is of the stored file.
   - Against the system importer: level within 0.05 dB, position within 0.5 frame (Task 3).
   - *If wrong:* our own scalar sinc (the table's fallback).
3. **RF64 and BW64 are read** (the owner's open question; default: yes). It is one more chunk in our own reader, and long recordings use it. Import writes CAF, which has no 4 GB limit. *If wrong:* delete one match arm. Exports over 4 GB as WAV stay refused.
4. **8-bit and 64-bit float WAV are read by our reader**, not Symphonia's, so WAV keeps one reader and its tests. Compressed WAV, and CAF files VizDAW didn't write, stay refused (backlog). *If wrong:* enable Symphonia's features.
5. **ALAC comes along** (`alac`): M4A files hold it, the system importer reads it, and it needs no code. Ogg, Opus and video stay out, because the Mac doesn't import them either.
6. **The sinc resampler (`Async::new_sinc`), not the FFT one.** Its memory doesn't depend on the two rates' common divisor, which a hostile header chooses. `sinc_len` 256 × ⌈from ÷ to⌉ (at most 4096), `BlackmanHarris2`, cubic, oversampling 256, automatic cut-off, `f32`.
7. **Rates from 1 000 to 768 000 Hz convert, by a factor of at most 256 either way.** A 10 MB file that says 1 Hz would otherwise become 480 GB. At the project's own rate nothing changes.
8. **A packet that fails to decode.** Before the first good one (an MP3 cut mid-stream) it becomes silence of its length, so time doesn't shift. After that the file is refused as damaged: silent holes are a wrong result. A file that just ends early imports what it holds, as WAV does.
9. **`rust-version` stays 1.86** in `Cargo.toml`. Raising it would switch on new clippy rewrites across the workspace. CI, the Mac and the box all have a newer rustc, and the README already asks for 1.88. *If wrong:* a one-line change and a lint sweep.

## Global Constraints

- **macOS behaviour is unchanged:** `importer()` returns `platform_macos::media::ExtAudioImporter` there; `platform-macos/src` isn't touched.
- **GPL-3.0-only:** no dependency outside MIT, Apache-2.0, BSD, ISC, Zlib, Unlicense, CC0, Unicode-3.0 and MPL-2.0. Run `cargo tree -p core-media -e normal --format '{p} {l}'` and paste it in the report.
- **No brand names** in repo or UI text: no vendor, DAW or plug-in names; licence notices are exempt. Format names (WAV, AIFF, FLAC, MP3, AAC, ALAC, RF64) are fine. The UI says "track", never "lane".
- **Exact messages**, after the `unsupported audio: ` prefix:
  - another kind of file: `{path}: this kind of audio file isn't read on this system; WAV, AIFF, FLAC, MP3 and M4A (AAC or ALAC) are`
  - a CAF VizDAW didn't write: `{path}: only VizDAW's own CAF files are read on this system`
  - a rate outside Ruling 7: `{path}: {from} Hz can't be converted to {to} Hz`
  - damage: `{path}: damaged {seconds} s in` (one decimal)
- **`core-media` denies** `unwrap_used`, `expect_used`, `indexing_slicing`, `panic` and missing docs outside tests.
- **Off the audio thread only.** Decoding and resampling run in jobs, as today.
- **Fixtures are synthetic.** They are built in code, or encoded from a sine while a test runs. No audio file is committed.
- **Every cargo command runs under a process-group alarm**, `fmt` and `clippy` included, with `export PATH="$HOME/.cargo/bin:$PATH"`:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p core-media
  ```
  The number is seconds: 1500 for one test target or `fmt`, 3000 for a crate, clippy or the e2e. On the Linux box `CARGO_BUILD_JOBS=12` is fine. Exit 142 is a hang to diagnose, never a pass.
- **Foreground only:** no background builds, and leave nothing running. Never kill a process you didn't start.
- **Before every commit:** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; on the Mac also the Linux check, `cargo clippy -p core-media -p core-ffi -p vizdaw-app -p vizctl --tests --target x86_64-unknown-linux-gnu -- -D warnings`; then the task's tests. Every task leaves both platforms green, with no `allow(dead_code)` waiting for a later one.
- **On the box** `importer()` is already `FileImporter`. **On the Mac**, to run `core-ffi` tests on it: change the macOS arm of `importer()` (`crates/core-ffi/src/media.rs:363`) to `Box::new(core_media::import::FileImporter)`, run the named tests, and put it back. `grep -c "Box::new(platform_macos::media::ExtAudioImporter)" crates/core-ffi/src/media.rs` must print 1 before a commit.
- **Safety:** tests use temporary homes; no GUI tools; never commit `target/`, `.DS_Store` or `.superpowers/`; don't push.
- **Review pace (owner):** reviews fix crashes, data loss and wrong overwrites or results. The rest goes to the backlog.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```

## What each task needs

| Task | Where | Can start now |
|---|---|---|
| 1 WAV kinds | Box or Mac | Yes, first |
| 2 Resampler | Box or Mac | Yes, first |
| 3 The importer converts | Box or Mac, plus one Mac-only test | After 2 |
| 4 Compressed formats | Box or Mac (network for the crates) | After 3 |
| 5 M4A delay | Box or Mac, plus one Mac-only test | After 4 |
| 6 The gates come off | Box best (the real Linux importer); CI proves the e2e | After 5 |
| 7 Docs | Any | After 6 |

The whole slice can be built on the box. Only two checks run on the Mac, against the system importer (Tasks 3 and 5): the controller runs them before the merge. Packages on the box (Ubuntu 26.04, rustc 1.100): `sudo apt-get install -y lame xvfb` (`lame` for Task 4's MP3 test, `xvfb` for Task 6's e2e). Tasks 1 to 3 need none.

**Shared files:** `Cargo.toml`, `Cargo.lock` (every slice; merge by re-running `cargo metadata`), `e2e_gpui.rs` (10r, 10t and H3 add tests at its end; this slice edits one branch in place), `.github/workflows/ci.yml` (H3), and the docs. 10r's Task 13 edits the Trash row of the gaps table; this slice edits the import row only.

## Review Focus

1. **A float file with NaN or infinity, at another rate (wrong result).** The filter would smear one bad sample over 256. They become 0 before filtering. Task 2.
2. **The last note's tail (wrong result).** The resampler's delay must not cut the end or shift the start. Tasks 2 and 3.
3. **A file whose name lies,** for example an M4A called `.mp3`: the content decides. Task 4.
4. **A cancel in the middle of a long conversion** stops within one chunk and leaves nothing in `Media/`. Task 3.
5. **A panic inside a decoder (crash)** becomes a refusal of that file, and the other files still import. Task 4.

## File Structure

| File | Responsibility |
|---|---|
| `crates/core-media/src/wav.rs` | adds `UInt8`, `Float64`, RF64 and BW64 |
| `crates/core-media/src/resample.rs` (new) | `Resampler`: streaming, interleaved |
| `crates/core-media/src/decode.rs` (new) | Symphonia behind two functions |
| `crates/core-media/src/mp4_trim.rs` (new) | an M4A's start and length from its edit list or tag |
| `crates/core-media/src/import.rs` | `FileImporter` joins them |
| `crates/core-media/tests/{resample,decode,decode_fuzz}.rs` (new) | behaviour and hostile input |

---

### Task 1: The missing WAV kinds

**Files:** Modify `crates/core-media/src/wav.rs`; test `crates/core-media/tests/{wav,wav_fuzz}.rs`.

**Interfaces:** Produces `WavEncoding::{UInt8, Float64}` (1 and 8 bytes). `WavReader`'s signatures don't change.

**Rules**
- 8-bit PCM is unsigned: `(v − 128) / 128`. 64-bit float narrows to `f32`.
- `RF64` or `BW64` with `WAVE`: the first chunk must be `ds64` (28 bytes or more; the rest is skipped). Its `u64` at body offset 8 is the data size **only when** the `data` chunk says `0xFFFFFFFF`. The frames are still cut to what the file holds. A `data` size of `0xFFFFFFFF` in a plain `RIFF` keeps today's meaning: read as far as the file goes, and no further than 4 GB (the Mac does the same).
- Chunk positions stay in checked `u64` arithmetic.

- [ ] **Step 1: Write the failing tests** in `wav.rs`:
  ```rust
  #[test]
  fn eight_bit_and_sixty_four_bit_read() {
      let u8s = wav(&plain(1, 1, 48_000, 8), &[], &[0u8, 128, 192]);
      assert_eq!(all(&open(&u8s).unwrap()), [-1.0, 0.0, 0.5]);
      let f64s: Vec<u8> = [-1.0f64, 0.0, 0.5].iter().flat_map(|v| v.to_le_bytes()).collect();
      assert_eq!(all(&open(&wav(&plain(3, 1, 48_000, 64), &[], &f64s)).unwrap()), [-1.0, 0.0, 0.5]);
  }
  ```
  Also: `rf64_takes_its_size_from_ds64` (both magics; a `LIST` chunk after the audio must not be read as samples); `a_ds64_size_past_the_end_is_cut`; `rf64_without_ds64_is_refused` ("damaged RF64 header"). Move the 8-bit, 64-bit and RF64 cases out of `what_the_reader_does_not_read_says_so`.
- [ ] **Step 2: Run** `cargo test -p core-media --test wav`. Expected: FAIL with "8-bit WAV isn't read".
- [ ] **Step 3: Implement,** and add the new encodings and `RF64` headers to `wav_fuzz.rs`'s generators.
- [ ] **Step 4: Run** `cargo test -p core-media`, then `VIZDAW_FUZZ_CASES=20000 cargo test -p core-media --test wav_fuzz`. Expected: PASS.
- [ ] **Step 5: Commit** `media: read 8-bit, 64-bit and RF64 WAV files`.

### Task 2: The resampler

**Files:** Create `crates/core-media/src/resample.rs`, `crates/core-media/tests/resample.rs`; modify `crates/core-media/{Cargo.toml,src/lib.rs}`, the root `Cargo.toml`, and `export.rs` (`scale_frames` becomes `pub(crate)`).

**Interfaces:** Produces, in `core_media::resample`:
```rust
/// Converts interleaved float between two rates. Streaming: the memory doesn't grow with the file.
pub struct Resampler { /* … */ }
impl Resampler {
    /// `Unsupported` outside 1 000..=768 000 Hz, for a factor over 256, or for 0 or over 64 channels. `from != to`.
    pub fn new(from: u32, to: u32, channels: u16) -> Result<Resampler, MediaError>;
    /// Whole frames, any number. Non-finite samples count as 0.
    pub fn push(&mut self, frames: &[f32], sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>) -> Result<(), MediaError>;
    /// Flushes the tail. Returns the frames given in all: exactly `export::scale_frames(pushed, from, to)`.
    pub fn finish(self, sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>) -> Result<u64, MediaError>;
}
```
- Skip `output_delay()` frames at the start, and push zeros at the end until the exact count is out. Fill blocks of 1024 input frames, so `push`'s chunk sizes can't change the result.
- In the root `Cargo.toml` add `[profile.dev.package.rubato] opt-level = 3`, or debug tests take minutes. Enable no `log` feature.

- [ ] **Step 1: Write the failing tests.** `sine(hz, rate, frames)` has amplitude 0.5. `fit(samples, hz, rate)` is a least-squares sine fit that returns amplitude, phase and the rest's RMS. Ignore 600 frames at each end.
  ```rust
  #[test]
  fn a_tone_keeps_its_level_place_and_purity() {
      for (from, to) in [(44_100, 48_000), (48_000, 44_100), (48_000, 96_000), (192_000, 44_100), (22_050, 48_000)] {
          let out = convert(&sine(997.0, from, from as usize), from, to, 1);
          assert_eq!(out.len() as u64, u64::from(to));
          let f = fit(&out, 997.0, to);
          assert!((20.0 * (f.amplitude / 0.5).log10()).abs() < 0.01, "{from} to {to}: level");
          assert!(f.phase_in_frames.abs() <= 0.5, "{from} to {to}: place {}", f.phase_in_frames);
          assert!(20.0 * (f.rest_rms / 0.5).log10() < -95.0, "{from} to {to}: rest");
      }
  }
  ```
  Also, each asserting its name:
  - `eighteen_kilohertz_passes` (48 to 44.1 kHz, within 0.1 dB) and `what_does_not_fit_is_gone` (23 kHz at 48 kHz to 44.1 kHz, and 30 kHz at 96 kHz to 48 kHz: the output's RMS is under −85 dBFS);
  - `the_length_is_exact`: 0, 1, 100, 1023, 1024, 1025 and 48 001 frames, at four rate pairs;
  - `chunk_sizes_do_not_change_a_bit`: chunks of 1, 7, 1024 and 10 000 frames give `to_bits()`-equal output;
  - `an_impulse_at_either_end_survives`: one at frame 0 and one at the last frame, each found within 1 frame with over 0.8 of its energy inside the output (Review Focus 2);
  - `channels_do_not_mix`: 3 channels, only channel 2 sounding; the others are exactly 0;
  - `a_nan_is_one_silent_sample` (Review Focus 1): equal to the same input with 0 there;
  - `rates_out_of_range_are_refused`: 999 Hz, 768 001 Hz, 1 000 to 768 000 Hz, 0 channels, 65 channels;
  - `memory_does_not_grow`: with `tests/common`'s `measure`, 10 s and 60 s peak within 1 MiB of each other, under 16 MiB for 2 channels.
- [ ] **Step 2: Run** `cargo test -p core-media --test resample`. Expected: it doesn't compile.
- [ ] **Step 3: Implement.** If a limit fails, change the parameters of Ruling 6 (first `f64`, then the length), never the limit, and report what was needed.
- [ ] **Step 4: Run** `cargo test -p core-media`. Expected: PASS, the new file in under 60 s.
- [ ] **Step 5: Commit** `media: a streaming sample-rate converter`.

### Task 3: The importer converts WAV and CAF

**Files:** Modify `crates/core-media/src/import.rs`, `crates/core-media/tests/{wav,wav_fuzz,export}.rs`; test also `crates/platform-macos/tests/media.rs`.

**Interfaces:** Consumes `Resampler`. Produces a private `fn converted(from, to, channels, decode: impl FnOnce(&mut Sink) -> Result<u64, MediaError>, sink) -> Result<u64, MediaError>`. It passes straight through when the rates match, and Task 4 uses it too. `CafImporter` is unchanged. `rate_refusal` goes.

- [ ] **Step 1: Write the failing tests.**
  - `wav.rs`: `another_rate_is_converted` replaces `another_rate_is_refused_and_leaves_nothing` and `RATE_MESSAGE`. A 44.1 kHz stereo WAV and a 44.1 kHz CAF of 44 100 frames, into a 48 kHz package, give `length_frames == 48_000`, rate 48 000, and a 441 Hz tone by `fit`.
  - `wav.rs`: `a_cancel_mid_conversion_leaves_nothing` (Review Focus 4): the flag is set from `progress`; the error is `Cancelled`, and `Media/` and `Media/.incoming/` are empty.
  - `export.rs`: `a_bounce_file_at_another_rate_has_the_expected_frames`: `write_partial(&FileImporter, <48 kHz float CAF>, …, rate 44 100, frames: Some(48_000))` gives `frames == 44_100`, as WAV, AIFF and CAF.
  - `wav_fuzz.rs`: when the rates differ, "frames out" is `scale_frames` of the probe's frames, and the peak allocation stays under 32 MiB.
  - `platform-macos/tests/media.rs` (Mac only): `file_importer_agrees_with_the_system`. For 44.1 to 48 and 48 to 44.1 kHz, a 1 s 441 Hz fixture through `ExtAudioImporter` and `FileImporter`: lengths within 1 frame, level within 0.05 dB, position within 0.5 frame (cross-correlate, then interpolate).
- [ ] **Step 2: Run** the named tests. Expected: FAIL with "this platform can't convert sample rates yet".
- [ ] **Step 3: Implement** `converted` in both arms of `decode`.
- [ ] **Step 4: Run** `cargo test -p core-media`, and on the Mac `cargo test -p platform-macos --test media`. Expected: PASS. The Linux-only tests that assert the rate refusal would now fail, so this commit also makes Task 6's changes to `vizdaw-app/tests/jobs.rs:717`, `core-ffi/tests/external.rs:1035` and the e2e branch at :2466. The bounce's own refusal (`same_rate`) stays until Task 6.
- [ ] **Step 5: Commit** `media: files at another rate convert without a system importer`.

### Task 4: AIFF, FLAC, MP3, AAC and ALAC

**Files:** Create `crates/core-media/src/decode.rs`, `crates/core-media/tests/{decode,decode_fuzz}.rs`; modify `import.rs`, `lib.rs`, `crates/core-media/Cargo.toml`, the root `Cargo.toml` (opt-level 3 for the `symphonia-*` crates used), `.github/workflows/ci.yml`.

**Interfaces:** Produces, `pub(crate)` in `core_media::decode`:
```rust
pub(crate) fn probe(path: &Path) -> Result<SourceInfo, MediaError>;
/// Interleaved float at the file's own rate, in chunks of whole frames; the frames given.
pub(crate) fn decode(path: &Path, sink: &mut dyn FnMut(&[f32]) -> Result<(), MediaError>, cancel: &AtomicBool) -> Result<u64, MediaError>;
```

**Rules**
- `symphonia = { version = "=0.6.1", default-features = false, features = ["aiff", "flac", "mp3", "isomp4", "aac", "alac", "pcm", "id3v1", "id3v2", "opt-simd"] }`. After adding it: `grep -rl "Incompatible With Secondary Licenses" ~/.cargo/registry/src/*/symphonia-*/src` must print nothing. Report the result.
- `sniff` reads 12 bytes. `FORM`…`AIFF` or `AIFC`, `fLaC`, `ID3`, an MPEG sync (`0xFF`, top three bits of the next byte set) and `ftyp` at offset 4 go to `decode`. WAV and VizDAW CAF stay as they are. No name hint is passed.
- The file is opened as `WavReader::open` does it: regular files only, `O_NONBLOCK`.
- Both functions run inside `catch_unwind`. A panic is `Unsupported("{path}: damaged 0.0 s in")`, with the seconds reached when known.
- The first audio track. Channels 1..=64, and a rate or channel count that changes midway is refused. Ruling 8 for bad packets. A packet that would decode to more than 2²⁰ frames is refused.
- `SourceInfo.format_name`: "AIFF", "FLAC", "MP3", "AAC", "ALAC". `bits` is the file's for AIFF, FLAC and ALAC, and 0 for the others. `frames` is 0 when the file doesn't say.
- MP3 delay and padding come off (Symphonia's gapless trimming; turn it on if the API asks).
- AAC that isn't LC is refused ("only AAC-LC is read"), from the object type in the decoder configuration. Never half of an HE-AAC file. One with implicit signalling can't be told apart: backlog.

- [ ] **Step 1: Write the failing tests** in `decode.rs`, through `FileImporter`:
  - `our_own_aiffs_read_back`: `PcmWriter` AIFF 16-bit, 24-bit and AIFF-C float, stereo; exact samples.
  - `a_flac_reads_bit_for_bit`: move `flac_of_unknown_length` from `crates/core-ffi/tests/dawproject.rs` into `core-media/tests/common/mod.rs` as `flac(samples: &[i16], total: u64)` (verbatim subframes, MD5 zero). `core-ffi` then takes the file in by `#[path]`. Samples are `i16 / 32768` exactly. A total of 0 probes as 0 frames and decodes in full.
  - `an_mp3_of_silence_has_its_length`: 40 MPEG-1 Layer III frames built in code (44.1 kHz, 128 kbit/s, a zero side info and body, 417 bytes) decode to 40 × 1152 frames of 0.
  - `a_real_mp3_lands_in_place`: when `lame` is on PATH, encode a WAV with an impulse at frame 20 000 of 44 100 with `lame --silent -b 192`. The decode has 44 100 frames ±1 and its peak within 2 frames of 20 000. Without `lame`: skip, but fail when `VIZDAW_REQUIRE_LAME=1`.
  - `the_content_decides_not_the_name` (extend): an AIFF called `a.mp3` and a FLAC called `b.wav` import (Review Focus 3).
  - `other_kinds_say_what_is_read`: `OggS`, a PNG header, 3 bytes and a third-party CAF each give their exact message.
  - `a_damaged_middle_is_refused`: one byte flipped in the 5th of 10 FLAC frames gives "damaged 0.3 s in"; `Media/` holds nothing. `a_cut_file_keeps_what_it_has`: the same file cut mid-frame gives the whole frames before it.
  - `a_compressed_file_converts_too`: a 44.1 kHz FLAC into 48 kHz, by `fit`.
- [ ] **Step 2: Run** `cargo test -p core-media --test decode`. Expected: FAIL with "only WAV and VizDAW CAF files".
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Fuzz.** `decode_fuzz.rs` has the shape and the limits of `wav_fuzz.rs` (2 s per case, 64 MiB peak). It damages the AIFF, FLAC and MP3 fixtures and a small M4A skeleton, and feeds random bytes after each magic. Run it with `VIZDAW_FUZZ_CASES=20000`. A panic that `catch_unwind` caught is a pass; a hang or a larger allocation is fixed by our own limit or the format's refusal, and reported (Review Focus 5).
- [ ] **Step 5: CI:** on Linux add `lame` to the first `apt-get install` line, and `VIZDAW_REQUIRE_LAME: "1"` to the `Test` step's `env` on that platform only.
- [ ] **Step 6: Commit** `media: read AIFF, FLAC, MP3, AAC and ALAC without a system importer`.

### Task 5: An M4A starts where it should

**Files:** Create `crates/core-media/src/mp4_trim.rs`; modify `decode.rs`; test `crates/core-media/tests/decode.rs`, `crates/platform-macos/tests/media.rs`.

**Interfaces:** Produces `pub(crate) struct Trim { pub skip: u64, pub frames: Option<u64> }` (source frames) and `pub(crate) fn read(file: &File, rate: u32) -> Result<Trim, MediaError>`. `decode` drops `skip` frames and stops after `frames`; `probe` counts them off.

**Rules**
- Walk `moov`: the first `trak` whose `mdia/hdlr` is `soun`; its `edts/elst`; `mdhd` and `mvhd` for the two time scales. Versions 0 and 1.
- Ignore empty edits (media time −1). One real edit: `skip` = media time × rate ÷ media scale, `frames` = segment duration × rate ÷ movie scale. A segment duration of 0 means no end. More than one real edit is refused: "an edited M4A isn't read".
- No edit list: `udta/meta/ilst/----` named `iTunSMPB`, hex fields 2 (skip), 3 (padding) and 4 (frames). Neither: nothing is trimmed.
- At most 4096 boxes and 8 levels, positioned reads, at most 64 KiB held, checked arithmetic. A bad size ends the walk with what was found.

- [ ] **Step 1: Write the failing tests:**
  - `decode.rs`, on box trees built in code: `the_edit_list_gives_skip_and_length`, `the_tag_stands_in`, `two_edits_are_refused`, `odd_boxes_never_hang` (a `moov` in itself, sizes 0, 1 and 7, a 64-bit size past the file; under 1 s).
  - `platform-macos/tests/media.rs`: give `Kind` `Aac` and `Alac` (M4A through `ExtAudioFile`). `m4a_lands_where_the_system_puts_it`: an impulse at frame 20 000 of 48 000; both importers give lengths within 1 frame and a peak within 2 frames of each other. ALAC is bit-exact.
- [ ] **Step 2: Run** them. Expected: the box tests don't compile. On the Mac the AAC peak is about 2112 frames late until Step 3.
- [ ] **Step 3: Implement,** and add box trees to `decode_fuzz.rs`.
- [ ] **Step 4: Run** `cargo test -p core-media`, and the Mac test. Expected: PASS. On a box build the controller runs the Mac test; don't merge without it.
- [ ] **Step 5: Commit** `media: an M4A's encoder delay is left out`.

### Task 6: The gates come off

**Files:** as listed; `crates/core-ffi/src/{media,bounce,stems}.rs` and tests.

| Where | Change |
|---|---|
| `core-ffi/src/media.rs:362, 375` | The doc: "elsewhere VizDAW's own reader and converter". `IMPORTER_RESAMPLES` goes |
| `core-ffi/src/bounce.rs:508-514, 595-604, 727-730` | `same_rate` and its two calls go |
| `core-ffi/src/stems.rs` | `resamples` (`tracks`, `read_with`, `problem`) and `other_rate` go; `will_convert` is the only answer. Its unit test keeps the converted half |
| `core-ffi/tests/stems.rs:468` | The `else` half goes. `vizdaw-gpui/tests/stems.rs:523`: any other long problem sentence |
| `format.rs` :140, :189, :318; `media_pool.rs` :8, :10, :328, :521, :644; `regions.rs` :6, :16, :265; `crossfades.rs:618`; `for_daw.rs:1028`; `bounce.rs:1335`; `external.rs` :38, :906; `dawproject.rs` :1511, :1531, :1587, :1626 | Take the `cfg` and its "needs the system importer" comment off |
| `bounce.rs:1358` `a_rate_change_without_the_system_converter_is_refused`; `external.rs:1035` `an_edit_saved_at_another_rate_changes_nothing` | Delete (the `external.rs` one in Task 3): the tests above pin the new behaviour |
| `vizdaw-app/tests/jobs.rs:717` (done in Task 3) | Becomes `a_wav_at_another_rate_imports_with_the_rest`, no `cfg`: 2 created, no problem |
| `vizctl/tests/e2e_gpui.rs:2466-2481` (done in Task 3) | The Linux branch goes; the `else` body is un-nested |

Gates that stay: AU, input, permission and record ones, `external.rs` :697 and :740 (case-insensitive volumes), and `dawproject.rs:1735` (AU state).

- [ ] **Step 1: Change the tests first,** and on the box run `cargo test -p core-ffi --test bounce a_bounce_at_another_rate` and `--test for_daw stems_align`. Expected: FAIL with "resampling needs the system importer".
- [ ] **Step 2: Change the code.** `grep -rn "IMPORTER_RESAMPLES\|same_rate(&fmt\|can't convert sample rates\|system importer" crates` lists only macOS docs and `CafImporter`'s own message.
- [ ] **Step 3: Run** `cargo test -p core-ffi -p vizdaw-app -p core-media` and `cargo test -p vizdaw-gpui --test stems` on the box. On the Mac: the same on the system importer, then the nine changed `core-ffi` files with the temporary arm. A tolerance in these tests (±1 frame, the shortened crossfade) must not be widened: a failure is a bug in Tasks 2 to 5.
- [ ] **Step 4: The e2e** `gpui_audio_import_plays_and_reports_media`, on the box under `xvfb-run` or in CI: `cargo build -p vizdaw-gpui -p vizdaw-scan -p vizdaw-mcp --features vizdaw-gpui/screenshot`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact gpui_audio_import_plays_and_reports_media`.
- [ ] **Step 5: Commit** `linux: convert sample rates and read AIFF, FLAC, MP3 and AAC`.

### Task 7: The docs

- [ ] **README:** the Linux sentence about rates and formats goes; add "Linux reads WAV, AIFF, FLAC, MP3, and M4A (AAC-LC or ALAC) files, and converts sample rates."
- [ ] **Checklist:** the gap row "Media import on Linux" gets its status, "Closed (slice H4)", with what stays refused (compressed WAV, foreign CAF, HE-AAC). Drop "until H4" from the external editor and `audio_import_…` rows. CI run numbers are the controller's.
- [ ] **Backlog:** the rows "WAV kinds Linux doesn't read" and "Linux import: rates and formats (H4)" are struck through as Done, with what is left. Add a row "H4 leftovers": compressed WAV, foreign CAF, HE-AAC with implicit signalling, `rust-version`, WAV that declares fewer valid bits than its container with a plain tag.
- [ ] **Manual checks:** L49's MP3, AIFF and 44.1 kHz refusals become "they import". Add **L60** (check it is free: `git grep -n "L60\b" $(git branch --format='%(refname:short)') -- docs/testing`). Do: on Linux, in a 48 kHz project, import a 44.1 kHz WAV, an AIFF, a FLAC, an MP3, an M4A from a phone or another program, and an RF64 over 4 GB if you have one; play each against the click. File › Project Settings… to 44.1 kHz, listen, Undo. Bounce at 44.1 and at 96 kHz and open the files in another program. Expect: the right pitch and length, no clicks at the ends; a file's first beat sits where the other program shows it.
- [ ] **Commit** `docs: rates and formats on Linux`.

## Risks

- **Symphonia's 0.6 API** was read from its docs, not compiled. Task 4 may need other call names; its tests and rules hold.
- **AAC patents.** The basic LC patents are old, but nobody here checked each country. Dropping the feature is one word in `Cargo.toml`.
- **Speed.** The long filter costs a few seconds for a song in a release build. If an import of a 5-minute stereo file takes over 10 s in release on the box, halve `sinc_len` only if Task 2's limits still hold.

## Outcome

Filled in by the controller after the merge: CI runs, deviations, and what went to the backlog.
