# 27.1.0 Host Track H3: Live Audio and MIDI on Linux Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** VizDAW on Linux plays, records and monitors through PipeWire, and plays, records and hears MIDI (tracks, step entry, MIDI learn, external destinations, control surfaces) through the ALSA sequencer, with the Mac's behaviour and settings.

**Architecture:**
- **One new crate, `platform-linux`,** with the same module and function names as `platform-macos` (`hal`, `midi`, `rt`, `sinks`, `permission`), so `core-ffi`'s live paths become one code path with a `platform` alias.
- **`libpipewire-0.3.so.0` and `libasound.so.2` are opened at run time** (`libloading`) through small declarations of our own. Nothing links them. The app starts without them, no task needs bindgen or a sysroot, and the whole crate builds, is linted and has its logic tested on the Mac.
- **Audio** is one `pw_filter` with mono float ports: two out, up to 64 in, one real-time callback. VizDAW picks the sink and the source itself and makes the links. **MIDI** is one sequencer client per listener and sender, with kernel timestamps both ways.

**Tech Stack:** Rust 2024; `libloading` 0.8.9, `libc`, `rtrb` 0.4 and `zbus` 5.13.2 (all in `Cargo.lock` already); PipeWire 0.3.65 or later; alsa-lib's sequencer API.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` (§2 goal 5, §4, §8, §11).
- Parity rows: "Linux gaps" of `2026-11-22-parity-checklist.md` (live audio and MIDI input; control-surface ports).
- The seam: `core-engine/src/backend.rs`; the Mac's side: `platform-macos/src/{hal,midi,rt,sinks,permission}.rs`.
- Earlier host plans and their Outcomes: H0, H1, H2.

## What was researched (2026-12-03)

| Fact | Source |
|---|---|
| `pipewire` 0.10.1 (2026-08-19, MIT, Rust 1.80) links libpipewire; `libspa-sys` needs bindgen, so libclang | crates.io API; docs.rs `libspa-sys` Cargo.toml |
| No safe `pw_filter` wrapper could be confirmed in it | pipewire-rs issue 29, cpal issue 554 (search results) |
| `pipewire-native` 0.2.0 (2026-09-30, MIT), the protocol in Rust, about 5,800 lines | crates.io API |
| `alsa` 0.12.1 (2026-07-31, Apache-2.0/MIT); `alsa-sys` 0.6.1 links libasound by pkg-config, bindgen optional | crates.io API; docs.rs Cargo.toml |
| `jack` 0.14.0 (2026-11-07, MIT), `dynamic_loading` by default | crates.io API |
| `cpal` 0.18.2 (2026-08-16, Apache-2.0), PipeWire and JACK features | crates.io API |
| `pw_filter` functions, events and flags at 0.3.65 (`CUSTOM_LATENCY` hands us each port's Latency; without it the filter keeps them) | 0.3.65 `src/pipewire/filter.h`, `filter.c` |
| `node.force-quantum`, `node.force-rate`, `node.lock-quantum`, `node.always-process`, `link.output.port`… exist at 0.3.65 | 0.3.65 `src/pipewire/keys.h`; added in 0.3.45 (release notes) |
| `spa_io_clock` up to `next_nsec` is the same at 0.3.65 and master; later fields were padding. `nsec` is `CLOCK_MONOTONIC` | `spa/include/spa/node/io.h` at both |
| A port's latency in frames is `quantum × buffer + rate + ns × rate / 10⁹`; links are made with `link-factory` | 0.3.65 `pipewire-jack.c` |
| `client-rt.conf` is needed for a real-time data thread before 1.4; since 1.3.81 asking for it warns, and 1.4.0 removed it | search results (upstream commit 24bcacc61, 1.4.0 notes) |
| rtkit: try `sched_setscheduler` first; `RLIMIT_RTTIME` and reset-on-fork must be set; kernel thread IDs | rtkit README |
| A hardware MIDI port drops output unless something is subscribed to it (the kernel opens it on subscribe) | kernel `sound/core/seq/seq_midi.c` |
| Debian 12: PipeWire 0.3.65, glibc 2.36. Debian 13: 1.4.2, 2.41. Ubuntu 26.04: 1.6.2 | packages.debian.org; ubuntuupdates.org |
| `ubuntu-latest` moved to Ubuntu 26.04 between 2026-10-19 and 2026-11-19 | GitHub changelog 2026-09-17 |
| Ubuntu's cloud kernels often lack the sound modules, so `/dev/snd/seq` is not expected in CI | Launchpad 1970586, 2054598 (nothing found on the runners themselves) |

**Versions targeted:** PipeWire 0.3.65 and glibc 2.36 (Debian 12). H4's packaging must build on a system no newer than that, or say so. `libc::gettid` (glibc 2.30) is fine.

**The Linux test box** (read by the controller, 2026-12-03): Ubuntu 26.04.1, kernel 7.0, x86_64, rustc 1.100.0, PipeWire 1.6.2 with WirePlumber, HDMI outputs and an onboard codec (analog in and out), no external interface, no hardware MIDI. Sequencer clients: System, Midi Through, two of PipeWire's. The user is in the audio group (`ulimit -r` 95).

## Global Constraints

- Worktree `~/workspace/vizdaw-host`, branch `slice-h3`. On the box: `~/vizdaw-host`, same branch.
- **Where a task is built:** each task says **Mac**, **Box** or **CI**. The controller runs the box over ssh. Implementers have no ssh: they hand over the exact commands. A task marked Box is not done until its box run passes.
- **Every cargo command on the Mac runs under a process-group alarm**, with `~/.cargo/bin` on PATH (`export PATH="$HOME/.cargo/bin:$PATH"`):
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 3000 cargo test -p platform-linux
  ```
  1500 seconds for one test target or `cargo fmt`, 3000 for a crate, the workspace clippy or an e2e. On Linux, `timeout -k 10 3000 …` does the same. Exit 142 (or 124) is a hang to diagnose, never a pass. Leave nothing running. Never kill a process you did not start.
- **Run every suite in the foreground.** Write the failing test first, and see it fail for the stated reason.
- **Before every commit:** `cargo fmt --all -- --check`; `cargo clippy --workspace --all-targets -- -D warnings`; `cargo clippy -p core-ffi --lib -- -D warnings`; the task's tests. Each task leaves the tree green, with no `#[allow(dead_code)]` left for a later one, except in the two `ffi.rs` files.
- **Linux code is checked on the Mac too:** `cargo clippy -p platform-linux -p core-ffi --lib --target x86_64-unknown-linux-gnu -- -D warnings` (the target's `std` is installed already in one toolchain). If a dependency's build script stops it, use the box and write that in the Outcome. Never install a sysroot.
- **The audio callback never blocks, allocates, locks, logs or makes a system call other than waking the render workers.** (PipeWire's own thread signals the graph around it.) Mark real-time functions `// RT`, as the Mac's. All `unsafe` is in `cabi.rs` (the loader its macro makes in the two `ffi.rs`), `pipewire/ffi.rs`, `pipewire/client.rs`, `pipewire/backend.rs`, `cycle.rs`, `seq/ffi.rs`, `seq/api.rs`, `rt.rs` and `clock.rs`, with a `// SAFETY:` per block. `lib.rs` has `platform-macos`'s lint block.
- **Never touch the user's session.** No test or tool changes the default device, a volume, WirePlumber's configuration or PipeWire's settings metadata. Tests use a private PipeWire daemon with null devices (Task 4) and VizDAW's own sequencer ports. The owner may be listening on the box: nothing plays on a real device there except the manual checks.
- **CI stays offline** (`VIZDAW_AUDIO=offline` in every e2e that exists). Live tests run only with `VIZDAW_LIVE_PIPEWIRE=1` or `VIZDAW_LIVE_SEQ=1`, and are skipped with a printed line otherwise. With the variable set, a missing daemon or `/dev/snd/seq` is a failure.
- **Test builds (`test-hooks`) never open a device or connect a real MIDI port**, as on the Mac.
- **Wording:** plain English; the UI says "track", never "lane". No vendor, DAW or plug-in brand names. PipeWire, WirePlumber, ALSA and JACK are platform facts. Strings not given here are the Mac's, unchanged.
- **Licence:** GPL-3.0-only. Added crates: none new to `Cargo.lock`. The two libraries are not shipped. `pipewire/ffi.rs` is transcribed from PipeWire's headers (MIT): keep their notice in the file and in `scripts/licence-texts/pipewire/`. `seq/ffi.rs` declares alsa-lib's interface (LGPL-2.1-or-later): name it in the file.
- **No GUI tools, no brand assets, no `.superpowers/`, no `target/` in commits.** Commit trailers:
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Review pace (the owner's rule):** reviewers fix only crashes, data loss, and wrong overwrites or results. The rest gets a backlog row.

**Files shared with work beside this, and the order:**

| With | Files | Order |
|---|---|---|
| 10r Task 3 | `core-ffi/src/surfaces.rs` (`load_from`, `service`) | 10r first; merge `next` before Task 9. H3 edits only `new_ports`, `system_ports`, two `cfg_attr` and comments |
| 10r Tasks 1 and 13 | `core-ffi/src/{media,rescue,retention}.rs` | 10r first; H3's Task 11 changes one line of `scratch_parent` after it. H3 leaves the Trash alone |
| 10t | `settings_window/mod.rs` | 10t first; H3's Task 10 adds one caption |
| H4 | `platform-linux/src/sinks.rs` (the synth), `core-ffi/src/bounce.rs` (`sinks`), `Cargo.lock`, `ci.yml`, `scripts/third-party-notices.sh`, `README.md` | H3's Tasks 1 and 8 first. H4 then fills `LinuxSinks`' Built-in Synth arm and takes `bounce.rs`, `media.rs` and the importers. H3 edits none of those three |
| all | checklist, manual checks, backlog | small, by row name, in Task 13 |

## Review Focus

1. **The device or PipeWire goes away while recording or playing.** No hang, no use-after-free, no lost take: the renderer always comes back, or is leaked and reported. Tests: `stop_gets_the_renderer_while_cycles_run` (Task 3), `a_daemon_that_dies_is_a_lost_device` (Task 4), `gpui_live_survives_the_daemon_going` (Task 12).
2. **A recorded region lands at the wrong time** (latency counted twice or not at all). Tests: `latency_is_split_so_the_round_trip_is_right` (Task 3), `the_loopback_delay_matches_what_is_reported` (Task 4), L56 by ear and eye.
3. **A graph whose block or rate is not the one asked for** (another program forces it; a block over 4096). Wrong pitch or silence. Tests: `a_long_cycle_is_rendered_in_pieces` (Task 3), `a_refused_rate_is_reported_not_assumed` (Task 4).
4. **A hanging note:** a note-off lost because a port was busy, or the sequencer client closed with events still queued. Tests: `a_busy_port_keeps_its_order_and_loses_nothing`, `closing_waits_for_the_last_event_then_silences` (Task 6).
5. **A struct of ours that does not match the installed library.** Memory corruption. Test: `the_declarations_match_the_headers` (Task 1), on the box and in CI.

## Where "not on this platform" is today

`grep` at ac33ca57. **H3** rows must work after this plan.

| Place | Today off macOS | Task |
|---|---|---|
| `core-ffi/src/host.rs:2095` `create_live`; `:1663, :1712, :1731-1741, :1757, :1844, :2033, :2231, :2359-2390, :2530, :2568, :2627, :2659-2702` (the device's output, reopen, events, buffer change, rebuild) | "live audio is macOS-only" | 8 |
| `host.rs:702-730` `live_input_allowed`, `admit_input`; `:754`, `:2244` | absent | 8 |
| `host.rs:1297, :1332, :1375` input device names, list and channels | empty, empty, `None` (so the picker offers two unnamed channels) | 8 |
| `host.rs:257, :307-314, :437, :460` the record listener | never connects | 9 |
| `host.rs:1250, :1414` destination and source lists | empty | 9 |
| `core-ffi/src/input.rs:63-137` step entry and "play a note to enter it" | hears nothing | 9 |
| `core-ffi/src/clock.rs:11-20` `now_ns` | nanoseconds since the first call, not the audio clock | 9 |
| `core-ffi/src/surfaces/ports.rs:157-178` `NoPorts`; `surfaces.rs:1794-1801, :2225, :2674` (Surfaces, the host-integration keyboard, MIDI learn) | every unit Disconnected | 9 |
| `vizdaw-play/src/{main.rs:4-9, :90-125, live.rs}` | "live playback needs macOS" | 8 |
| `core-ffi/tests/input_thread.rs:10`, `tests/record.rs:685`, `host.rs:4158` (tests) | macOS only | 8 |
| `vizdaw-app/src/lane_inputs.rs:49` (the opening note) | right as it is: PipeWire asks nothing | – |
| `core-ffi/src/{retention.rs:269}` | 10r Task 13 | no |
| `core-ffi/src/{media.rs:368, bounce.rs:511, :596, :727, :843}`, `core-media/src/import.rs` | host track H4 | no |
| `core-ffi/src/{plugins.rs, catalog.rs, dawproject.rs}`, `vizdaw-scan`, `vizdaw-play/src/plugins.rs` | AU: macOS only for good | no |

VizDAW sends and follows no MIDI clock or MTC on the Mac (`surfaces.rs` ignores `F8`), so there is none here.

## File map

| File | Responsibility |
|---|---|
| `crates/platform-linux/src/lib.rs` | `#![cfg(unix)]`, modules, lints |
| `…/src/pipewire/ffi.rs` | `struct Lib` (the symbols), `#[repr(C)]` types, keys |
| `…/src/pipewire/pod.rs` | reads a Latency pod (safe, on bytes) |
| `…/src/pipewire/graph.rs` | `GraphModel`: nodes, ports, defaults; picking sink, source and links |
| `…/src/pipewire/client.rs` | thread loop, core, registry, default metadata, links |
| `…/src/pipewire/backend.rs` | `PipeWireBackend: AudioBackend` |
| `…/src/cycle.rs` | the real-time cycle, the renderer's slot, the time arithmetic |
| `…/src/hal.rs` | the Mac's names: `output_devices`, `input_devices`, `input_device_list`, `input_channels_of`, `available` |
| `…/src/seq/{ffi,api,event,out,listener}.rs` | sequencer symbols; the `SeqApi` seam; events ↔ bytes; sending; listening |
| `…/src/midi.rs` | the Mac's names: `list_sources`, `list_destinations`, `list_destination_refs`, `MidiSystem`, `SourceListener`, `SourceSink`, `now_ns` |
| `…/src/{rt,sinks,permission,clock}.rs` | `LinuxRtPlatform`, `LinuxSinks`, always-granted input, `CLOCK_MONOTONIC` |
| `…/src/testing.rs` (feature `test-daemon`) | the private PipeWire daemon |
| `crates/core-engine/src/devices.rs` | `InputDevice`, `pick`, `audible_ns`, shared by both platforms |
| `crates/core-ffi/src/platform.rs` | the alias |

---

### Task 1: The build recipe, the crate, the loaders and the header check

**Builds on:** Mac. **Proved on:** Box and CI (the header check).

**Files:**
- Create: `crates/platform-linux/Cargo.toml`, `src/{lib,clock}.rs`, `src/pipewire/{mod,ffi}.rs`, `src/seq/{mod,ffi}.rs`, `tests/ffi_headers.rs`; `docs/testing/linux-audio-build.md`; `scripts/licence-texts/pipewire/COPYING`
- Modify: `.github/workflows/ci.yml`, `scripts/third-party-notices.sh` (print that text as it does the SDK's)

**Interfaces:**
- Produces:
```rust
// pipewire/ffi.rs
pub struct Lib { /* one fn pointer per symbol, and the Library that owns them */ }
/// The library, opened once per process and never closed. The text says why not.
pub fn lib() -> Result<&'static Lib, &'static str>;
pub const MIN_VERSION: (u32, u32, u32) = (0, 3, 65);
// seq/ffi.rs: the same shape, for libasound.so.2
// clock.rs
pub fn now_ns() -> u64; // CLOCK_MONOTONIC
```

- [ ] **Step 1: The recipe** (`docs/testing/linux-audio-build.md`):
  - **To build or run VizDAW:** nothing new. The GUI packages of `README.md` are enough.
  - **The box, for H3's tests:** already there: `clang`, `pkg-config`, `libpipewire-0.3-dev`, `libspa-0.2-dev`, `libasound2-dev`, `alsa-utils`, `pipewire-bin`. Missing, for the other suites: `sudo apt-get install ninja-build xvfb`. `libclang-dev` is not needed by this design.
  - **The box commands:** `cd ~/vizdaw-host && git fetch && git checkout slice-h3 && git pull --ff-only`, then each task's own line. If the branch is not pushed, the controller sends it with `git push <box> slice-h3`, never by force.
  - **CI (`ubuntu-latest`, 26.04):** `sudo apt-get install -y libpipewire-0.3-dev libspa-0.2-dev libasound2-dev pipewire pipewire-bin`, a step of its own after "GPUI system packages".
- [ ] **Step 2: Write the failing test** `the_declarations_match_the_headers`. It writes a C program to a temp folder that includes `<pipewire/pipewire.h>`, `<pipewire/filter.h>`, `<pipewire/extensions/metadata.h>`, `<spa/param/latency-utils.h>` and `<alsa/asoundlib.h>` and prints `name value` for each `sizeof`, `offsetof` and constant. It compiles it with `cc $(pkg-config --cflags libpipewire-0.3 alsa)`, runs it and compares with a table made from our types by `size_of` and `offset_of!`. On the Mac it is skipped. With `VIZDAW_REQUIRE_LINUX_HEADERS=1` (CI and the box) a missing `cc` or header fails.

  The table has, for PipeWire: `spa_list`, `spa_hook`, `spa_callbacks`, `spa_interface`, `spa_dict`, `spa_dict_item`, `spa_fraction`, `spa_pod`; `spa_io_clock`'s members up to `next_nsec`; `spa_io_position`'s `clock`; every member of `pw_filter_events`, `pw_core_events`, `pw_registry_events`, `pw_metadata_events`, and of the method tables `pw_core_methods` and `pw_registry_methods` and `pw_metadata_methods` as far as we call into them, and their `…_VERSION_…` numbers (0.3.65's, or a smaller one the library accepts; `pw_filter_events` is 1); `PW_FILTER_FLAG_RT_PROCESS` 4, `PW_FILTER_FLAG_CUSTOM_LATENCY` 8, `PW_FILTER_PORT_FLAG_MAP_BUFFERS` 1; `SPA_PARAM_Latency` and its seven keys. For ALSA: `snd_seq_event_t` and its parts, the `SND_SEQ_EVENT_*` numbers and `SND_SEQ_PORT_CAP_*`/`TYPE_*` bits used.
- [ ] **Step 3: Run** it on the box. Expected: FAIL to compile (no types).
- [ ] **Step 4: Implement.**
  - `Lib` uses `libloading::Library` (SONAMEs `libpipewire-0.3.so.0`, `libasound.so.2`), is kept in a `OnceLock<Result<…>>`, and calls `pw_init(null, null)` once. A missing symbol is an error, never a panic. Only exported functions are loaded. What the headers do inline (`pw_core_sync`, `pw_core_get_registry`, `pw_registry_bind`, `pw_core_create_object`, the `add_listener`s) goes through the method tables of `spa_interface`.
  - The version comes from `pw_get_library_version()`, parsed by a pure `parse_version(&str) -> Option<(u32, u32, u32)>`. Older than `MIN_VERSION` is the third error.
  - Error texts: `NO_LIBRARY` = "PipeWire is not installed. VizDAW's live audio on Linux needs PipeWire 0.3.65 or later."; `TOO_OLD` = "This PipeWire is too old. VizDAW's live audio on Linux needs PipeWire 0.3.65 or later."
  - Unit tests on the Mac: `versions_parse` ("1.6.2" → (1, 6, 2), "0.3.65", "1.4.0~rc" → (1, 4, 0), "" → `None`), `a_missing_library_is_an_error` (a loader that takes the SONAME, given one that cannot exist).
- [ ] **Step 5: Run** on the Mac `cargo test -p platform-linux`; on the box `VIZDAW_REQUIRE_LINUX_HEADERS=1 timeout -k 10 1500 cargo test -p platform-linux`. Expected: PASS, with the header test run, not skipped.
- [ ] **Step 6: CI:** the package step, and `VIZDAW_REQUIRE_LINUX_HEADERS: "1"` in the "Test" step's `env` (the test ignores it off Linux).
- [ ] **Step 7: Commit** `platform-linux: the crate, the run-time loaders and the header check`.

### Task 2: The rules both platforms share

**Builds on:** Mac. Proved by: Mac and CI.

**Files:**
- Create: `crates/core-engine/src/devices.rs`
- Modify: `core-engine/src/{lib,input,error}.rs`, `platform-macos/src/{hal,midi}.rs`, `core-ffi/src/error.rs`
- Test: `core-engine/src/devices.rs` and `input.rs` (moved unit tests), `core-ffi/tests/errors.rs`

**Interfaces:**
- Produces, moved as they are and re-exported from where they were:
  - `core_engine::devices::{InputDevice { name, uid }, pick, pick_index, audible_ns}`
  - `core_engine::input::plan_reconnect<I: PartialEq>(connected: &[(I, SourceKey)], present: &[(I, SourceKey)]) -> (Vec<usize>, Vec<usize>)`
  - `BackendError::Unavailable(String)` ("{0}"), which `VizError` takes as `NoDevice { message }`

- [ ] **Step 1: Write the failing test** in `core-ffi/tests/errors.rs`:
```rust
let e: VizError = BackendError::Unavailable("PipeWire is not running.".into()).into();
assert!(matches!(e, VizError::NoDevice { message } if message == "PipeWire is not running."));
```
  Move `pick_prefers_the_uid_and_refuses_an_ambiguous_name`, `a_block_is_heard_one_output_latency_later` and `a_reconnect_touches_only_new_gone_or_renamed_sources` with their code.
- [ ] **Step 2: Run** `cargo test -p core-ffi --test errors`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** No behaviour changes on the Mac.
- [ ] **Step 4: Run** `cargo test -p core-engine -p platform-macos` and the errors test. Expected: PASS.
- [ ] **Step 5: Commit** `core: device and port rules for both platforms`.

### Task 3: The audio logic, with no system under it

**Builds on:** Mac. Nothing else is needed.

**Files:**
- Create: `platform-linux/src/pipewire/{pod,graph}.rs`, `src/cycle.rs`
- Test: the modules' own tests; `platform-linux/tests/cycle_rt.rs` (its own binary with `core_engine::rt_check::CountingAlloc`, as `core-engine/tests/rt_alloc.rs`)

**Interfaces:**
```rust
// pod.rs
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Latency { pub input: bool, pub min: LatencyPart, pub max: LatencyPart }
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct LatencyPart { pub quantum: f32, pub rate: i32, pub ns: i64 }
/// `bytes` is a whole pod (its 8-byte header and body). Bad or short bytes are `None`.
pub fn read_latency(bytes: &[u8]) -> Option<Latency>;
impl LatencyPart { pub fn frames(&self, buffer: u32, rate: u32) -> u32; }

// graph.rs
pub enum GraphEvent {
    Node { id: u32, props: Props }, Port { id: u32, props: Props },
    Removed(u32), Default { key: String, value: Option<String> },
}
pub type Props = BTreeMap<String, String>;
#[derive(Default)] pub struct GraphModel { /* nodes, ports, default sink and source names */ }
impl GraphModel {
    pub fn apply(&mut self, e: GraphEvent);
    pub fn outputs(&self) -> Vec<DeviceNode>;
    pub fn inputs(&self) -> Vec<DeviceNode>;
    pub fn default_output(&self) -> Option<DeviceNode>;
    /// `None`: the output's own input ("Same as output").
    pub fn input_for(&self, output: Option<&DeviceNode>, key: Option<&str>) -> Option<DeviceNode>;
    pub fn links(&self, me: u32, out: &DeviceNode, input: Option<&DeviceNode>) -> Vec<(u32, u32)>;
}
pub struct DeviceNode { pub id: u32, pub uid: String, pub name: String, pub device: Option<u32>,
    pub priority: i32, pub inputs: Vec<PortInfo>, pub outputs: Vec<PortInfo> }
pub struct PortInfo { pub id: u32, pub index: u32, pub channel: String }

// cycle.rs
pub struct Clock { pub nsec: u64, pub rate: u32, pub position: u64, pub duration: u32 }
pub struct Slot { /* AtomicPtr<RtContext>, stopping: AtomicBool */ }
impl Slot {
    pub fn put(&self, ctx: Box<RtContext>) -> Result<(), Box<RtContext>>;
    /// Off the audio thread: waits at most `limit` for a cycle to hand it back.
    pub fn take(&self, limit: Duration) -> Option<Box<RtContext>>;
}
pub struct Latencies { /* AtomicU32: playback and capture totals in frames */ }
/// One graph cycle. `outs` and `ins` are planar, `None` for a port with no buffer. // RT
pub fn run(slot: &Slot, clock: &Clock, lat: &Latencies, outs: &mut [Option<&mut [f32]>; 2], ins: &[Option<&[f32]>]);
pub fn device_part(total: u32, buffer: u32) -> u32; // total.saturating_sub(buffer)
```

**Rules:**
- **A device is a node** whose `media.class` is `Audio/Sink` or `Audio/Duplex` (outputs), `Audio/Source`, `Audio/Source/Virtual` or `Audio/Duplex` (inputs). A sink's monitor ports are never an input. Its **stable ID is `node.name`**, its display name `node.description`, else `node.nick`, else `node.name`. `core_engine::devices::pick` matches a saved one.
- **"Same as output"** is, for a Duplex node, itself; else the input whose `device.id` is the output's, the highest `priority.session` first, then the lowest `node.name`. None: no input, as a Mac output without one. An explicit key that is not there is `BackendError::NoDevice`, never another device.
- **Output links:** our left and right to the sink's `FL` and `FR` ports, else its first two playback ports; a mono sink gets both. **Input links:** our input `n` from the source's port `n` (by `port.id`), at most `MAX_INPUT_CHANNELS`. **A channel's name** is the port's `audio.channel`, and for `AUX0`… "Input 1"…
- **Default output:** the `default` metadata's `default.audio.sink` (`{"name":"…"}`), else the output with the highest `priority.session`.
- **Time:** a block's first frame is heard at `clock.nsec` plus the playback latency (`audible_ns`). `InputBlock.delay_frames` is playback plus capture, the whole totals. `StreamInfo`'s two latencies are the totals less one buffer each (`device_part`), because `InputInfo::round_trip_frames` adds two buffers.
- **A cycle longer than the renderer's `max_frames`** is rendered in pieces of at most that, each with its own time. A jump in `clock.position` (not the last one plus its duration) raises `Faults::XRUN`.
- **A panic** is caught: silence from then on and `Faults::PANIC`, as `hal.rs` `io_proc`.
- **The slot:** the cycle swaps the pointer out, renders, and stores it back. `take` sets `stopping` (the cycle then no longer takes it), and swaps until it gets it or the limit passes. The renderer is never dropped on the audio thread.

- [ ] **Step 1: Write the failing tests:**

  | Test | Asserts |
  |---|---|
  | `a_latency_pod_is_read` | a hand-written object pod (direction Input, quantum 1.0/1.0, rate 48/48, ns 0/0) reads; `min.frames(128, 48000)` = 176; `LatencyPart { quantum: 0.5, rate: 0, ns: 1_000_000 }.frames(256, 48000)` = 176 |
  | `short_or_foreign_pods_are_none` | every prefix of it, a pod of another type, a size past the end: `None`, no panic |
  | `same_as_output_is_the_same_hardware` | a codec sink and source with device 41, a second card: `None` picks 41's source; the HDMI sink with no source: `None` |
  | `a_saved_device_is_found_by_node_name_or_a_unique_description` | two inputs with one description: by `node.name` yes, by description no |
  | `a_missing_chosen_input_is_not_replaced` | an unknown key → `None` |
  | `links_go_to_front_left_and_right` | a 5.1 sink with `RL` first: FL and FR; a mono sink: two links to one port; input ports out of order by ID are linked by `port.id` |
  | `the_default_follows_the_metadata_then_the_priority` | both, and after `Removed` of the default node |
  | `latency_is_split_so_the_round_trip_is_right` | playback 176, capture 160, buffer 128: `delay_frames` 336, parts 48 and 32, `48 + 32 + 2 * 128 == 336` |
  | `a_long_cycle_is_rendered_in_pieces` | `duration` 10 000 with `max_frames` 4096: three calls, 4096, 4096, 1808; their `host_time_ns` are 4096 frames apart; the output is whole |
  | `a_jump_in_the_clock_is_an_xrun` | position 0, 128, 384 at 128 frames: one `XRUN` |
  | `a_port_without_a_buffer_is_silence` | the missing input reads zeros, never the last cycle's |
  | `stop_gets_the_renderer_while_cycles_run` | a thread calls `run` in a loop; 200 rounds of `put` and `take(1 s)` each give the same renderer back, and after a `take` no cycle renders |
  | `a_panic_goes_silent_and_is_reported` | as the Mac's |
  | `cycle_rt.rs`: `a_cycle_never_allocates` | `rt_check::count()` is 0 over 100 cycles with a loaded engine and eight inputs |

- [ ] **Step 2: Run** `cargo test -p platform-linux`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** the same. Expected: PASS.
- [ ] **Step 5: Commit** `platform-linux: the audio cycle, the device rules and the latency arithmetic`.

### Task 4: The PipeWire backend and its private daemon

**Builds on:** Mac (compiles, lints). **Proved on:** Box first, then CI.

**Files:**
- Create: `platform-linux/src/pipewire/{client,backend}.rs`, `src/{hal,testing,permission}.rs`, `tests/pipewire_live.rs`, `examples/with_daemon.rs` (runs the command after `--` against a private daemon, for checks from a shell)
- Modify: `platform-linux/Cargo.toml` (feature `test-daemon`), `.github/workflows/ci.yml`

**Interfaces:**
- Consumes: Task 1 `Lib`; Task 2 `pick`, `BackendError::Unavailable`; Task 3 everything.
- Produces:
```rust
pub struct PipeWireBackend; // new(), info(), workgroup() -> None, and AudioBackend
// hal.rs, as platform_macos::hal, read from a short connection of its own (1 s limit):
pub fn output_devices() -> Vec<String>;
pub fn input_devices() -> Vec<String>;
pub fn input_device_list() -> Vec<InputDevice>;
pub fn input_channels_of(key: Option<&str>) -> Option<(u32, Vec<String>)>;
/// Why there is no live audio now; `None`: there is.
pub fn unavailable() -> Option<String>;
// permission.rs: MicAccess, microphone() -> Granted, request_microphone(_) -> Granted, DENIED_MESSAGE
// testing.rs
pub struct Daemon; // Daemon::start() -> Daemon; .dir(); .kill(); .restart() (same folder); .add_device(name)/.remove_device(name); Drop kills and waits
```

**Rules:**
- **Open:** connect (a running daemon is needed: `NOT_RUNNING` = "PipeWire is not running. VizDAW's live audio on Linux needs it. VIZDAW_AUDIO=offline starts VizDAW without an audio device."), one registry round trip, pick the devices, make the filter, wait for its ports, make the links, wait for cycles. Each wait has a limit (2 s for the whole open) and an error.
- **Filter properties:** `node.name` and `node.description` "VizDAW", `media.type` Audio, `media.category` Duplex, `media.role` Production, `node.autoconnect` false, `node.always-process` true, `node.pause-on-idle` false. With a buffer size asked for: `node.latency` "128/48000", `node.force-quantum` 128, `node.lock-quantum` true. With a rate: `node.rate` "1/48000", `node.force-rate` 48000. Each port: `format.dsp` "32 bit float mono audio", `port.name` (`out_1`, `out_2`, `in_1`…), flag `MAP_BUFFERS`. Connect with `RT_PROCESS | CUSTOM_LATENCY`.
- **The real-time thread** is PipeWire's. Below 1.3.81 the context asks for `config.name` "client-rt.conf"; from there on nothing.
- **What opened is what the cycles say:** wait up to 1 s for the rate and the buffer asked for, then report `clock.rate` and `clock.duration` as they are. The host mutes regions on another rate, as on the Mac.
- **Links** use `link-factory` with `link.output.port` and `link.input.port`, without `object.linger`, so they go with us. Links the user makes are left alone.
- **Events:** a removed sink or source in use, a core error or a filter error → `DeviceLost` once. When following the default, another `default.audio.sink` → `DefaultDeviceChanged`. Another rate or duration for 4 cycles → `SampleRateChanged`, `BufferSizeChanged` once each. The same counts the new value as known, so two programs forcing sizes cannot make a restart loop faster than the host polls.
- **`stop`** takes the renderer back (limit 1 s; else the context is leaked and `Os { call: "pipewire stop", status: -110 }` comes back). **Drop** stops the thread loop before it destroys filter, core and context. No lock of ours is held while PipeWire's loop lock is waited for.
- **The daemon** is `pipewire -c <dir>/vizdaw-test.conf` with `PIPEWIRE_RUNTIME_DIR=<dir>` (a temp folder), from 0.3.65's `minimal.conf` without `rt`, `api.alsa.*` and the two `hw:0` objects, plus a `default` metadata object, the Dummy driver and two `support.null-audio-sink` adapters: "VizDAW Test Duplex" (`Audio/Duplex`, stereo, `device.id` unset) and "VizDAW Test Sink". `testing.rs` sets the variable for the test process, and refuses to run when it is not under the temp folder. `add_device` and `remove_device` use `pw-cli` against that daemon only.

- [ ] **Step 1: Write the failing tests** (`pipewire_live.rs`, one at a time under a `Mutex`, skipped without `VIZDAW_LIVE_PIPEWIRE=1`):

  | Test | Asserts |
  |---|---|
  | `the_devices_are_listed_with_stable_ids` | two outputs, one input; `uid` is the `node.name`; two channels "FL", "FR" |
  | `it_opens_at_the_rate_and_buffer_asked_for` | 48 000/256, then 44 100/128 (the daemon allows both): `StreamInfo` says so, and the engine's position moves |
  | `a_refused_rate_is_reported_not_assumed` | 12 345 Hz: `open` is `Ok` with the rate it really runs at, or an error; never `sample_rate == 12345` with cycles at another rate |
  | `the_loopback_delay_matches_what_is_reported` | one impulse out on Test Duplex, found in its input: within one buffer of `delay_frames`; the test prints the difference, which goes in the Outcome |
  | `an_unplugged_device_is_lost_once` | `remove_device` → one `DeviceLost`; `stop` still gives the renderer |
  | `a_new_default_is_reported_only_when_following` | by `pw-metadata` on the private daemon |
  | `a_daemon_that_dies_is_a_lost_device` | `kill` while running: `DeviceLost`, `stop` within 1 s, `open` says `NOT_RUNNING` |
  | `open_stop_close_fifty_times` | no error, no leaked node (`pw-dump` has no "VizDAW") |

  On the Mac and in every build: `unavailable_names_the_library` (no libpipewire → `NO_LIBRARY`).
- [ ] **Step 2: Run** on the box: `VIZDAW_LIVE_PIPEWIRE=1 timeout -k 10 1500 cargo test -p platform-linux --features test-daemon --test pipewire_live -- --test-threads 1 --nocapture`. Expected: FAIL to compile.
- [ ] **Step 3: Implement.** The Mac's `cargo clippy` and `cargo test -p platform-linux` stay green.
- [ ] **Step 4: Run** it on the box. Expected: PASS. Then run it 20 times in a loop: a single failure is a bug to fix. Afterwards `pw-dump` in the user's own session must show no VizDAW node, and `wpctl status` the same defaults as before.
- [ ] **Step 5: CI:** a step "PipeWire backend (Linux, private daemon)", `timeout-minutes: 10`, with the same command. If the runner has no real-time rights, the tests must still pass: none asserts that there are no xruns.
- [ ] **Step 6: Commit** `platform-linux: live audio through PipeWire`.

### Task 5: Real-time workers

**Builds on:** Mac. **Proved on:** Box.

**Files:**
- Create: `platform-linux/src/rt.rs`, `tests/rt_live.rs`

**Interfaces:**
```rust
pub struct LinuxRtPlatform; // RtPlatform; waker() is StdPlatform's (a futex)
pub fn promote_current_thread(period_ns: u64) -> Result<(), String>;
pub fn default_workers() -> usize; // min(performance cores - 1, 7)
pub fn performance_cores_at(sys: &Path) -> usize; // tests pass a temp folder
```

**Rules:**
- Priority 60, capped by `RLIMIT_RTPRIO` or rtkit's `MaxRealtimePriority`; `SCHED_FIFO | SCHED_RESET_ON_FORK`, always below PipeWire's own thread.
- First `pthread_setschedparam`. On `EPERM`, rtkit by zbus's blocking API on the system bus (`org.freedesktop.RealtimeKit1`, `MakeThreadRealtimeWithPID(pid, tid, priority)`), after lowering `RLIMIT_RTTIME` to `RTTimeUSecMax` when it is higher. At most 2 s, then an error. Only the first worker job waits for it, as the pool calls `promote` outside a job.
- A refusal raises `THREAD_POLICY_FAILED`, which the Faults popover names already; playback goes on.
- `zbus` is a dependency for `target_os = "linux"` only. Elsewhere that half answers "no rtkit here".
- Performance cores: the distinct `(physical_package_id, core_id)` under `devices/system/cpu/cpu*/topology`, only the CPUs of `devices/cpu_core/cpus` when that file exists (a hybrid CPU). At least 1.

- [ ] **Step 1: Write the failing tests.** Mac: `cores_are_counted_once_per_pair_of_threads` (8 CPUs, 4 cores → 4), `a_hybrid_cpu_counts_its_fast_cores` (`cpu_core/cpus` "0-3,8" with three pairs → its cores), `an_empty_sys_is_one_core`. Box (`rt_live.rs`, `VIZDAW_LIVE_RT=1`): `a_thread_gets_fifo_by_limits` (`sched_getscheduler` is FIFO, priority 60); the controller runs `a_thread_gets_fifo_by_rtkit` with `(ulimit -r 0; …)` in the desktop session, and records when rtkit is missing.
- [ ] **Step 2: Run.** Expected: FAIL to compile. **Step 3: Implement. Step 4: Run** on the Mac and the box. Expected: PASS.
- [ ] **Step 5: Commit** `platform-linux: real-time workers by limits or rtkit`.

### Task 6: The MIDI logic, with no sequencer under it

**Builds on:** Mac. Nothing else is needed.

**Files:**
- Create: `platform-linux/src/seq/{api,event,out,listener}.rs`
- Test: the modules' own tests, on `FakeSeq`

**Interfaces:**
```rust
// api.rs: what the code above needs of a sequencer client. The real one is Task 7's.
pub struct SeqPort { pub client: i32, pub port: i32, pub client_name: String, pub port_name: String,
    pub source: bool, pub destination: bool, pub no_export: bool }
pub trait SeqApi: Send {
    fn client(&self) -> i32;
    fn ports(&self) -> Vec<SeqPort>;
    fn make_port(&mut self, name: &str, kind: PortKind) -> Result<i32, BackendError>;
    fn connect_to(&mut self, own: i32, to: (i32, i32)) -> Result<(), BackendError>;
    fn connect_from(&mut self, own: i32, from: (i32, i32)) -> Result<(), BackendError>;
    fn disconnect_from(&mut self, own: i32, from: (i32, i32));
    /// `at_ns` from now (0: at once). `Err(Again)`: the pool is full, try later.
    fn send(&mut self, own: i32, in_ns: u64, e: &SeqEvent) -> Result<(), SendError>;
    /// The client's queue time now, ns.
    fn queue_ns(&mut self) -> u64;
}
pub enum PortKind { VirtualSource, Output, Input }
// event.rs
pub enum SeqEvent { Short { kind: u8, channel: u8, param: u32, value: i32 }, Sysex(Vec<u8>) /* listed kinds only */ }
pub fn to_bytes(e: &RawEvent<'_>, out: &mut [u8; 12]) -> usize; // 0: not MIDI. No allocation
pub fn from_bytes(msg: &[u8]) -> Option<SeqEvent>;
pub fn event_host_ns(now_ns: u64, queue_now_ns: u64, event_queue_ns: u64) -> u64;
pub fn port_info(p: &SeqPort) -> MidiPortInfo;
pub fn listed(p: &SeqPort, own: &[i32]) -> bool;
// out.rs: RingMidiOut: MidiOut, Lanes { drain, shutdown } ; listener.rs: Connections over SeqApi
```
`RawEvent` borrows a SysEx chunk from the library's buffer. Fix its shape to what `snd_seq_event_input` gives.

**Rules:**
- **Full name:** the port's name when it begins with the client's name, else "client port", with the spaces trimmed; `short` is empty (no Linux build saved a short name); `unique_id` is `client * 256 + port`. `match_port`, `SourceKey::of`, `source_keys` and the pickers' rules then hold unchanged.
- **Listed:** exported ports with the capability (readable and subscribable for a source, writable and subscribable for a destination), except client 0, VizDAW's own clients (a process-wide list of client numbers) and clients whose name begins "PipeWire-" (their ports repeat the hardware's). "Midi Through" stays, as a loopback bus does on the Mac.
- **Incoming time:** `now − (queue now − event's queue time)`, with both clocks read once per wake-up. Never later than now, never 0.
- **Messages:** note on and off, key pressure, controller, programme, channel pressure, bend (−8192…8191 ↔ 0…16383), 14-bit controllers, RPN and NRPN as their controllers, system real-time and common, SysEx. SysEx comes in pieces: gathered to 64 KiB (`MAX_SOURCE_SYSEX`), over it dropped and counted, as the Mac's. The scratch is allocated once per listener.
- **Sending:** `send` is wait-free into an `rtrb` ring of 4096 (`MIDI_RING_CAPACITY`; a SysEx is several packets, all or none). A thread drains each ring every millisecond. A future stamp is scheduled `host_ns − now` ahead in the client's queue, a past one goes at once. `Again` leaves the packet at the front of its own ring and goes on with the other rings.
- **Closing:** drain, wait for the last scheduled event (at most 500 ms: closing the client throws its queue away), then All Notes Off and sustain off on the 16 channels of every output, then close.
- **A destination is subscribed to**, one output port of ours each: a hardware port that nobody subscribed to drops what it gets.

- [ ] **Step 1: Write the failing tests:** `messages_survive_the_round_trip` (every kind above, bytes → event → bytes; bend 0, 8192 and 16383); `a_sysex_in_three_pieces_is_one_message`; `an_oversized_sysex_is_dropped_and_the_next_arrives`; `the_time_is_when_it_was_played` (`event_host_ns(1_000_000, 900_000, 850_000) == 950_000`; an event ahead of the queue → now); `ports_go_by_their_full_names` ("Keyboard" + "Keyboard MIDI 1" → "Keyboard MIDI 1"; "Synth" + "Port 0" → "Synth Port 0"); `two_equal_keyboards_share_a_key`; `what_is_not_listed`; `a_reconnect_keeps_keys_while_a_note_is_held` (through `source_keys`, with a reused client number under another name); `a_busy_port_keeps_its_order_and_loses_nothing` (10 × `Again`, then note-on before note-off; the other ring is not delayed); `closing_waits_for_the_last_event_then_silences`; `a_full_ring_refuses_and_says_so`.
- [ ] **Step 2: Run** `cargo test -p platform-linux seq`. Expected: FAIL to compile. **Step 3: Implement. Step 4: Run.** Expected: PASS.
- [ ] **Step 5: Commit** `platform-linux: MIDI events, port names, sending and listening`.

### Task 7: The sequencer client

**Builds on:** Mac (compiles). **Proved on:** Box. CI only compiles it and checks the headers: its kernel is not expected to have `/dev/snd/seq`.

**Files:**
- Create: `platform-linux/src/{midi,sinks}.rs`, `tests/seq_live.rs`
- Modify: `seq/api.rs` (`AlsaSeq: SeqApi`)

**Interfaces:**
- Produces, as `platform_macos::{midi, sinks}`: `list_sources()`, `list_destinations()`, `list_destination_refs() -> Vec<(u32, MidiPortInfo)>`, `MidiSystem::new(name)` with `MidiBackend`, `SourceListener::{connect_all, connect_own_only, reconnect, reconnect_keeping, sources, keys, dropped}`, `SourceSink`, `now_ns()`; `LinuxSinks: SinkFactory`, `VIRTUAL_SOURCE_NAME` "VizDAW Out".

**Rules:**
- `snd_seq_open("default", DUPLEX, NONBLOCK)`. A failure is `Unavailable("the ALSA sequencer is not available ({reason})")`; the reason is `snd_strerror`'s. A MIDI 1.0 client: the kernel converts what MIDI 2.0 devices send.
- The input port has `timestamping`, `timestamp_real` and the client's started queue. The listener thread waits in `poll` on the sequencer's descriptors and an `eventfd` that Drop writes, then Drop joins it. The sink runs in `catch_unwind`.
- `snd_seq_set_client_pool_output(2000)`; events go out with `snd_seq_event_output_direct`.
- `LinuxSinks` makes the virtual source and the destinations. **Built-in Synth is a silent instrument until H4** (`SilentSynth`). An error instead would mark every track that plays it unroutable.

- [ ] **Step 1: Write the failing tests** (`VIZDAW_LIVE_SEQ=1`, `connect_own_only`, so no real port is touched): `a_note_arrives_with_its_time` (sent 20 ms ahead through our virtual source: within 3 ms of the stamp), `a_thousand_messages_keep_their_order`, `a_four_kilobyte_sysex_arrives_whole`, `a_port_that_comes_later_is_connected_by_a_reconnect`, `our_own_source_is_not_listed`, `drop_ends_the_thread` (20 listeners, one after another). In every build: `no_sequencer_is_an_error_not_a_panic`.
- [ ] **Step 2: Run** on the box: `VIZDAW_LIVE_SEQ=1 timeout -k 10 1500 cargo test -p platform-linux --test seq_live -- --test-threads 1 --nocapture`. Expected: FAIL to compile. **Step 3: Implement.**
- [ ] **Step 4: Run** on the box, 20 times. Expected: PASS. The controller also notes `aconnect -l` before and after (equal), and the exact port names the box lists.
- [ ] **Step 5: Commit** `platform-linux: MIDI through the ALSA sequencer`.

### Task 8: The engine host plays through PipeWire

**Builds on:** Mac. **Proved on:** Mac (no regression), Box, CI.

**Files:**
- Create: `crates/core-ffi/src/platform.rs`
- Modify: `core-ffi/Cargo.toml` (`platform-linux` for Linux), `src/{lib,host}.rs`, `tests/{input_thread,record}.rs`; `vizdaw-play/Cargo.toml`, `src/{main,live,signal}.rs`; `scripts/third-party-notices.sh` needs nothing (path crate)

**Interfaces:**
```rust
// core-ffi/src/platform.rs
#[cfg(target_os = "macos")] pub use platform_macos::{hal, midi, permission, rt, sinks};
#[cfg(target_os = "linux")] pub use platform_linux::{hal, midi, permission, rt, sinks};
#[cfg(target_os = "macos")] pub(crate) type LiveBackend = hal::CoreAudioBackend;   // and LivePlatform, LiveSinks
#[cfg(target_os = "linux")] pub(crate) type LiveBackend = platform_linux::pipewire::PipeWireBackend;
```

- [ ] **Step 1: Write the failing tests:** remove `#![cfg(target_os = "macos")]` from `tests/input_thread.rs` (its `DENIED_MESSAGE` now from `vizdaw_ffi::platform::permission`) and the `cfg` at `record.rs:685` and `host.rs:4158`, for macOS and Linux both.
- [ ] **Step 2: Run** them for Linux (`--target` clippy, then the box). Expected: FAIL to compile on Linux.
- [ ] **Step 3: Implement.** In `host.rs` every `target_os = "macos"` of the table's Task 8 rows becomes `any(target_os = "macos", target_os = "linux")`, its `not(…)` likewise, and `platform_macos::` becomes `crate::platform::`. No second copy of any function. `rt_env` uses `workgroup()`, which is `None` on Linux. The last `create_live` (another system) says "live audio is not available on this platform; set VIZDAW_AUDIO=offline". `vizdaw-play` gets the same alias in a `platform.rs` of its own. Leave the importers, `bounce.rs` and the Trash alone.
- [ ] **Step 4: Run** on the Mac `cargo test -p core-ffi -p vizdaw-play`; on the box the same, then, after `cargo build -p vizdaw-play --features rt-check`, `cargo run -p platform-linux --features test-daemon --example with_daemon -- timeout -s INT 5 target/debug/vizdaw-play fixtures/demo.vizdaw --seq Song` (0 allocations). Expected: PASS; `input_thread` runs on Linux.
- [ ] **Step 5: Commit** `core: live audio on Linux`.

### Task 9: MIDI, step entry, MIDI learn and the surfaces on Linux

**Builds on:** Mac. **Proved on:** Box, CI. **Waits for** 10r Task 3 to be merged into `next`, and `next` into this branch.

**Files:**
- Modify: `core-ffi/src/{host,input,clock}.rs`, `src/surfaces.rs`, `src/surfaces/ports.rs`; comments that say "CoreMIDI" where both are meant
- Test: `surfaces/ports.rs`, `clock.rs` (unit tests)

**Interfaces:**
- Consumes: `crate::platform::midi`.
- Produces: `CoreMidiPorts` is `SystemPorts`, compiled for both systems over `crate::platform::midi::{MidiSystem, SourceListener, list_destination_refs}`.

- [ ] **Step 1: Write the failing test** `the_clock_is_the_audio_clock`: on Linux `now_ns()` is within 50 ms of `clock_gettime(CLOCK_MONOTONIC)` read beside it, also on the first call.
- [ ] **Step 2: Run** on the box. Expected: FAIL (it starts at 0).
- [ ] **Step 3: Implement** as in Task 8, for the Task 9 rows of the table. `NoteInput::start`'s comment loses "0 off macOS". `NoPorts` stays only for other systems.
- [ ] **Step 4: Run** `cargo test -p core-ffi` on the Mac and the box, and the `--lib` clippy on both. Expected: PASS. On the box the controller runs `vizctl` against an app started on the private daemon with `aseqsend` or a second VizDAW port as the keyboard: a track armed for "All MIDI Inputs" records it, the Step Entry pane enters it, a learned Play plays, and a surface added on "Midi Through Port-0" reads Connected (its echo is expected: remove it after).
- [ ] **Step 5: Commit** `core: MIDI, step entry and control surfaces on Linux`.

### Task 10: The app says why there is no live audio

**Builds on:** Mac. Proved by: Mac and CI.

**Files:**
- Modify: `core-ffi/src/host.rs` (`#[uniffi::export] pub fn audio_unavailable() -> Option<String>`: `None` offline and on the Mac; else `hal::unavailable()`, in `catch_unwind`); `vizdaw-app/src/{session,testing}.rs` (`CoreCalls::audio_unavailable`, `FakeCore::set_audio_unavailable`); `vizdaw-gpui/src/settings_window/mod.rs` (`read_devices` reads it too, off the UI thread; a caption under "Input device")
- Test: `vizdaw-gpui/tests/settings_window.rs`, `vizdaw-app/tests/transport.rs`

- [ ] **Step 1: Write the failing tests:** `the_audio_tab_says_why_there_is_no_audio`: with `FakeCore::set_audio_unavailable(Some("PipeWire is not running.…"))` the tree has "No live audio: PipeWire is not running.…", and with `None` it has no such text. `play_without_audio_says_why`: `NoDevice { message: NOT_RUNNING }` from `play` → the alert's text is "No audio output: " and the message, and the transport stays stopped.
- [ ] **Step 2: Run.** Expected: the first FAILS to compile; the second may pass: keep it. **Step 3: Implement. Step 4: Run** `cargo test -p vizdaw-app -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `app: say why there is no live audio`.

**What each system then does:** no PipeWire library, or none running, with or without a JACK server or bare ALSA: VizDAW starts, edits and saves; Play, arming and Record alert with the text; `VIZDAW_AUDIO=offline` gives the offline device. No `/dev/snd/seq` (a container, CI): the pickers list no MIDI ports, and the Faults popover says "MIDI input is unavailable: the ALSA sequencer is not available (…)" once a live host starts. Neither is a crash, and neither stops the other.

### Task 11: Untitled songs record to the disk, not to a memory disk

**Builds on:** Mac. Proved by: Mac and CI. **Waits for** 10r (its Tasks 1 and 2) to be merged.

On Debian 13, Fedora and others `/tmp` is in memory. A long take of an untitled song there fills the RAM and is gone after a power cut. 10r left this as owner question 1, for before H3.

**Files:**
- Modify: `core-ffi/src/media.rs` (`scratch_parent`), its comment
- Test: `core-ffi/src/media.rs` (unit)

- [ ] **Step 1: Write the failing test** `untitled_songs_go_to_the_data_folder_on_linux`: a pure `fn default_scratch(linux: bool, support: &Path, temp: &Path) -> PathBuf` gives `support` when `linux`, else `temp`.
- [ ] **Step 2: Run.** Expected: FAIL to compile. **Step 3: Implement:** `scratch_parent`'s last fallback is `default_scratch(cfg!(target_os = "linux"), &recovery::support_dir(), &temp_dir())`, so packages are in `~/.local/share/vizdaw/VizDAW-untitled/`. The test-hooks folder and `VIZDAW_SCRATCH_DIR` still win. Check that 10r's launch rescue and its `closed` marker go by `scratch_parent()` and need no change; a folder that cannot be made is the error it is today.
- [ ] **Step 4: Run** `cargo test -p core-ffi`. Expected: PASS. **Step 5: Commit** `core: untitled songs record to the data folder on Linux`.

### Task 12: End to end on a private daemon

**Builds on:** Box. **Proved on:** Box and CI.

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (append), `vizctl/Cargo.toml` (Linux dev-dependency `platform-linux` with `test-daemon`), `.github/workflows/ci.yml`

- [ ] **Step 1: Write the failing tests** (`#[cfg(target_os = "linux")]`, `#[ignore]` as the others, skipped without `VIZDAW_LIVE_PIPEWIRE=1`; `App::start_live(home, &daemon)` sets `PIPEWIRE_RUNTIME_DIR` and no `VIZDAW_AUDIO`):
  - `gpui_live_plays_records_and_lists_devices`: `state.get input` has two channels, "FL" and "FR". Play: the position moves and the device reads "VizDAW Test Duplex". Arm an audio track on In 1, record 2 s of the metronome through the loopback, stop: one region, its length within 50 ms, its samples not all zero. Save, reopen: it is there.
  - `gpui_live_survives_the_daemon_going`: kill the daemon while recording: the app answers within 5 s, the take up to then is a region or is in `record.recover`, and Play alerts with `NOT_RUNNING`. `restart()`: Play plays.
  - `gpui_starts_without_pipewire`: `PIPEWIRE_RUNTIME_DIR` an empty folder: a window opens, a note is added and saved, Play answers the text.
- [ ] **Step 2: Run** on the box under `xvfb-run` with `--test-threads 1 live`. Expected: FAIL for the missing parts, or pass where Tasks 8–10 did the work; a wrong result is fixed at its own task's code.
- [ ] **Step 3: CI:** in the "GPUI end to end" step set `VIZDAW_LIVE_PIPEWIRE: "1"` and raise its limit by 5 minutes. The other e2e keep `VIZDAW_AUDIO=offline`.
- [ ] **Step 4: Run** CI. Expected: PASS. **Step 5: Commit** `e2e: live audio on Linux against a private PipeWire`.

### Task 13: The docs

**Files:** the checklist, `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, `README.md`, the design (§11), this plan's Outcome.

- [x] **Step 1: Checklist.** The two "Linux gaps" rows for H3 get their status with the test names. The Surfaces rows (`surface.*`, "Settings: Surfaces", "Add Surface", plan 5f-1) lose "no MIDI ports until H3". Linux cells only after CI. The "Built-in Synth" gap stays H4's: it is silent in live playback until then.
- [x] **Step 2: README.** Drop "wait for the PipeWire and ALSA work"; live audio needs PipeWire 0.3.65 or later; drop `VIZDAW_AUDIO=offline` from the run line and say what it is for. The design's §11: PipeWire natively, MIDI by the ALSA sequencer, with a date.
- [x] **Step 3: Manual checks.** First check that `grep -nE "\| (M48|L55|L56|L57|L58|L59) \|" docs/testing/manual-checks.md` prints nothing. L25 becomes "open", pointing at L55–L59; L40 and L50 lose "until H3".
  - **M48 (Mac, regression):** play a song with audio and a hardware synth; record audio and a keyboard; change the buffer size and the input device while playing; unplug the interface while recording, plug it in; step entry from the keyboard; a control surface connects. As before this slice.
  - **L55 (Linux, the device):** Settings › Audio: the devices and their names; Same as output; each buffer size with the round trip shown; "No live audio…" after `systemctl --user stop pipewire.socket pipewire` with VizDAW closed, then started (the owner starts PipeWire again). A 44.1 kHz and a 48 kHz project. Another program plays at the same time. Unplug a USB or HDMI output while playing; change the system's output. Expected: clean sound, the right pitch, playback goes on at the new output, no crash.
  - **L56 (recording, by ear and eye):** a cable from the output to the input: record the metronome; the clicks are within 1 ms of the grid, or the Latency trim that makes them so is noted. Monitor an input at 64 and 128 frames. Record 30 minutes on eight tracks if an interface has them. No click, and no xrun in Faults at 128.
  - **L57 (MIDI):** a keyboard with several ports: full names in the pickers; record it; two equal keyboards; unplug it while a note is held, plug it in, arm again; step entry; a learned control and command; a hardware synth as a destination with Measure; a 1 ms-tight hi-hat.
  - **L58 (surfaces):** an MCU or HUI unit and the host-integration keyboard. Its "DAW" port's name on Linux (the filter wants the words of `core_surface::kontrol::is_daw_port`): write down what `aconnect -l` prints. Faders, displays, unplug and replug.
  - **L59 (real time):** the DSP load with a large song; Faults has no "thread policy" line in a desktop session; the same from a user not in the audio group, if there is one.
- [x] **Step 4: Backlog.** New rows for "Not in this slice" items that have none, and "Host track H3: review leftovers".
- [x] **Step 5: Fill the Outcome** (with Task 4's measured loopback difference). **Step 6: Commit** `docs: host track H3 checklist, manual checks and backlog`.

## Order

Today, without the box: **1 (all but its last proof), 2, 3, 6**, and Task 5's core counting. 2, 3 and 6 are independent of one another after Task 1's crate exists. With the box: 1's proof, 4, 5, 7. Then 8, 9 (after 10r), 10, 12; 11 whenever 10r is in; 13 last. One CI run after 4, one after 9, one at the end: not per commit.

## What proves what

| Proof | Where |
|---|---|
| The device rules, the cycle, the latency sums, the MIDI conversion, names and order | Mac, every run |
| No allocation in the cycle | Mac and Linux |
| Our declarations against real headers | Box and CI (1.6.2). **Not** against 0.3.65: by hand on a Debian 12 container before the release (H4) |
| The backend against a real daemon, loss, rebuild, the loopback | Box and CI, private daemon with null devices |
| The sequencer | Box only |
| rtkit, `SCHED_FIFO` | Box only |
| A real device, its latency, a keyboard, a surface, the sound | The owner: L55–L59 |

## Not in this slice

- **Live audio without PipeWire** (ALSA directly, a plain JACK server). Its users get the text and the offline device. A JACK backend would fit the same seam.
- **A setting for the offline device.** `VIZDAW_AUDIO=offline` stays the way.
- **An output device setting.** The Mac has none either: both follow the system's default.
- **PipeWire MIDI ports, MIDI 2.0 on Linux, MIDI clock and MTC, MIDI in a sandbox.**
- **The portals** for a sandboxed app (real-time and device access): packaging, if H4 chooses Flatpak.
- **Flushing denormal numbers on x86 render threads:** performance only; a backlog row.
- **The Built-in Synth's sound, other rates and formats, packaging:** H4.
- **A MIDI destination that comes back** is heard again after the next load, as on the Mac.

## Rulings made while planning

1. **PipeWire natively, not through its JACK interface.** The JACK library is a separate package, is not on the library path on some systems, and gives no stable device names, default-device news or rate choice. Cost if wrong: Task 4 is written again over `jack`; Tasks 3, 8 and 12 stay.
2. **Both libraries are opened at run time, with our own declarations.** A linked libpipewire would stop the app from starting where it is missing, and needs libclang and a sysroot. Cost if wrong: an error in a declaration corrupts memory; the header check is the guard. The way back is the `pipewire` and `alsa` crates behind the same seams (two files each).
3. **Not cpal** (separate streams, so no common clock for input and output, and less control over rate and links), and **not `pipewire-native`** (young: first published 2025-09). Cost if wrong: some code of ours that a crate would have had.
4. **MIDI by the ALSA sequencer, not PipeWire.** The repo's docs say so; the spec says PipeWire. The sequencer has kernel timestamps and scheduling outside the audio cycle, which is the seam CoreMIDI shaped; it works without an audio graph; PipeWire shows its ports to other programs. Cost if wrong: Task 7 and half of Task 6.
5. **VizDAW makes its own links** and asks the session manager for none. Cost if wrong: `node.autoconnect` and `target.object`, one function.
6. **The rate and the buffer are forced while VizDAW has the device open,** as it sets the Mac's device. Other programs then run at them too. Cost if wrong: drop two properties, and lower latency is only a wish.
7. **The stable ID is `node.name`.** It survives a restart and a replug in the same port. Another profile of the card has another name, and reads "(not connected)". Cost if wrong: a match by `device.id`'s name.
8. **"Same as output" never falls back to another card.** On the box with HDMI as the default output it means no input, until one is chosen. Cost if wrong: one branch in `input_for`.
9. **Ports have no short names on Linux.** Cost if wrong: one line in `port_info`.
10. **The floor is PipeWire 0.3.65 and glibc 2.36** (Debian 12). Cost if wrong: `MIN_VERSION`, and another header check.
11. (Superseded: H5 merged first and the synth plays live; see the Outcome.) **Built-in Synth is silent live on Linux until H4,** rather than an error on every track. Cost if wrong: one arm in `LinuxSinks`.
12. (Superseded by the owner, 2026-12-04: `~/Music/VizDAW/Untitled Song <n>/` on both systems; see the Outcome.) **Untitled songs move to the data folder on Linux (Task 11).** Cost if wrong: one line; packages that a refused Trash left behind are no longer cleaned at a restart.
13. **CI's sequencer is not relied on.** Cost if wrong: one `modprobe` line and `VIZDAW_LIVE_SEQ=1`.

## Owner questions (no task waits)

1. **Ruling 6:** may VizDAW set the whole system's rate and buffer while it has the device? Default: yes, as on the Mac.
2. **Ruling 12:** untitled songs in `~/.local/share/vizdaw` on Linux? Default: yes. **Answered (owner, 2026-12-04):** `~/Music/VizDAW/Untitled Song <n>/` on both systems.
3. **Is live audio without PipeWire wanted for 27.1.0?** Default: no.
4. **A real interface, a keyboard and a surface on the Linux box** for L55–L58: which, and when? Default: the release waits for L55–L57; L58 may stay open as a known gap.

## Outcome

Filled by Task 13 (2026-12-04). Branch `slice-h3`, merged with `origin/next` (slices 10t, H4, H5, 10r) at 09b89b4f and eb912ea7; the last code commit is a2982971 (each untitled folder's own owner token, after the re-review); before it f0ddf2a5 (the final review's fix wave), 44584bd8 (Task 11's review fix) and f1020e01 (Task 11). Not pushed when this was written; CI has not run on the slice yet.

**What was built.** Linux plays, records and monitors through PipeWire (`libpipewire` opened at run time with our own declarations, checked against the real headers by `ffi_headers`), and plays, records and hears MIDI through the ALSA sequencer (`libasound` the same way): tracks, step entry, MIDI learn, external destinations and control surfaces. The render workers are made real time by the audio group's limits or by rtkit. Settings › Audio says why there is no live audio. The Built-in Synth plays live through `core_synth::instrument` (the merge of H5). Untitled songs record to `~/Music/VizDAW/Untitled Song <n>/` (Task 11). The docs: the parity checklist's two Linux gaps and its Surfaces rows, `docs/testing/manual-checks.md` (M48, L55 to L59), the backlog (new rows and "Host track H3: review leftovers"), the README and the design's section 11 and goal 5.

**Task 4's measured loopback difference.** On the box, against the private daemon with null devices, `the_loopback_delay_matches_what_is_reported` gives, every run (20 runs in a row): block 1024, the impulse found 1024 frames after it was sent, 0 reported; block 256, found 256, 0 reported. So the difference between the found delay and the reported `delay_frames` is one block, the feedback link's. Task 4's report says the same: a real device's offset is proved only by L56's cable check.

**Proofs run** (the merge report and the task reports): on the Mac, `cargo test -p core-ffi -p core-engine -p core-synth -p vizdaw-app` 4087 passed after the merge, and 3542 after Task 11; on the Linux box, `core-ffi`, `core-engine`, `core-synth` and `platform-linux` 2125 passed after the merge, the GPUI and app tests under Xvfb 3642, and 5078 passed after Task 11 (clippy clean on both). After Task 11's review fix (44584bd8): Mac `core-ffi` 1430, box `core-ffi` 1439. The final review's fix wave (an untitled folder is taken only by this machine's VizDAW, in its pid namespace, and only while it is the very folder a song made): see `task-11-report.md`, "Final-review fix wave". Live, against a private PipeWire daemon and VizDAW's own sequencer ports: `pipewire_live` 9 of 9, `seq_live` 15 of 15, `rt_live` 13 of 13, core-ffi `live_pipewire` 4 of 4, and the three live end-to-end tests (`gpui_live_plays_records_and_lists_devices`, `gpui_live_survives_the_daemon_going`, `gpui_starts_without_pipewire`). The user's session was compared before and after each run: the same. Not proved here: the declarations against PipeWire 0.3.65 (by hand in a Debian 12 container before the release), and anything with a real device (L55 to L59).

**The rulings.** Rulings 1 to 10 and 13 stood. **Ruling 11 (the Built-in Synth is silent live until H4) is superseded:** H5 merged first and the synth plays live. **Ruling 12 (untitled songs in the data folder) is superseded** by the owner's answer of 2026-12-04: `~/Music/VizDAW/Untitled Song <n>/` on both systems (on Linux the XDG music folder, else `~/Music`). The preflight's F1 to F20 rulings overrode the plan where they differed (F17: MIDI by the ALSA sequencer, goal 5 amended in the design).

**Owner questions.** 1 (the system's rate and buffer set while VizDAW has the device): the default stands, yes, as on the Mac; not yet confirmed by the owner. 2 (untitled songs): **answered**, see above. 3 (live audio without PipeWire in 27.1.0): the default stands, no. 4 (a real interface, keyboard and surface on the box): open; the release waits for L55 to L57, and L58 may stay a known gap.

**Notes for the owner's checks.** On the owner's Ubuntu Studio setup the system forces `clock.force-quantum 1024` and `clock.force-rate 48000` at login (its `ubuntustudio-pwconfig-start.service`), so every program runs at them; VizDAW reports what the cycles say, and mutes a 44.1 kHz song's regions there, as on the Mac (L55). rtkit refuses over ssh (polkit), so its test is L59's, in the desktop session. A worker that runs 200 ms without sleeping ends VizDAW when real time came through rtkit; a heavy song gives dropouts only (measured on the box).

**Left.** The "Not in this slice" items and the review leftovers are in `docs/feature-backlog.md` ("Host track H3: review leftovers" and the rows above it). The Linux cells of the checklist are ticked after the PR's CI run.
