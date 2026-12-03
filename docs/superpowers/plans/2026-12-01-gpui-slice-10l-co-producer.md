# 27.1.0 Slice 10l: Co-Producer Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's Co-Producer, at parity with the README section "Co-Producer, time coaching and close prompts" (README 395–438) and its plan 8a–8f steps (334–367).
- Settings › Co-Producer turns the Co-Producer socket on and off, shows the server's path, the saved copies, the unsaved songs' notes and copies, the apps that may change songs without asking, and Time. Its two alerts are "Delete notes and copies?" and "Delete all time records?".
- `vizdaw-mcp` reaches the GPUI app on `<support>/co-producer.sock`. Every Co-Producer call runs as Swift's `CoProducerCommands.run` ran it: requests as one undo step, previews and tokens, applies, notes, exports, starter projects, the plug-in list, reads and time records.
- A change that needs the composer's yes opens "Allow Co-Producer to Change Your Song?" on the song's window. Allow counts only for a real press. Standing approvals live in the login Keychain on macOS and in the Secret Service on Linux.
- Time counting ("Count where my time goes") samples the window in use, counts undo bursts, repeated tasks and long menu hunts, and writes nothing while off.
- `settings.co_producer`, `settings.co_producer_answer`, `settings.co_producer_metrics`, `settings.delete_time_records` and `automation.write` answer on the developer channel as Swift's did.
- A Co-Producer track header and mixer strip show the owner's badge glyph (three overlapping circles) in the accent colour.

**What exists already (not planned again):**
- **The core is complete** and is not changed. These exist:
  - every Co-Producer session call (`core-ffi/src/session.rs:4999-5579`, `session/co_producer_mixer.rs:92`, `session/co_producer_creative.rs:38-135`) and `project_id` (`:12055`);
  - the gate, the roles and the peer hook (`core-control/src/co_producer.rs`, `server.rs:46-91,706-733`), the registry rows (`registry.rs:370-372,3538-3546,4105-4125`);
  - the result rows and their JSON (`core-ffi/src/control.rs:1023-1135`, `result_json` `:1758`), `PeerRow` (`:621`), `control_command_reads` and `control_host_busy` (`:2377,2385`);
  - the macOS audit token (`platform-macos/src/peer.rs:27`);
  - time records (`core-ffi/src/metrics/mod.rs`: `MetricsRecorder` `:179-395`, `metrics_summary` `:428`, `metrics_overview` `:452`, `metrics_delete_all` `:458`), stand-ins (`core-ffi/src/stand_ins.rs:115,122`) and `co_producer_plugins` (`mixer_chores.rs:195`).
- **In the GPUI app** (earlier slices):
  - File › Open Co-Producer Copy… and `file.open_copy` (S7);
  - the close and quit questions, README 433–438 (S2: `vizdaw-app/src/close_prompts.rs`, `shell.rs:1936`, `lib.rs:272`);
  - Compact's "Remove Old Co-Producer Copies?" and Window › Song Notes (S10j);
  - Make Mine on headers and strips, the accent colour bar and the " (Co-Producer)" name (S10h);
  - `DocSession::{co_producer_copies_size, co_producer_copies, remove_co_producer_copies, project_id}` and `FakeSession::{set_co_producer, set_strip_co_producer}`.
- **Missing, and planned here:** all of Swift's app layer for Co-Producer. There is no Co-Producer socket, no `co_producer.*` handling, no approval sheet or store, no time counting, no stand-ins model, no `automation.write` on the developer channel, no Settings tab (a placeholder at `settings_window/mod.rs:1151`), and no badge.

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/CoProducerSettings.swift`, `M/SupportFolder.swift` → `vizdaw-app/src/co_producer/settings.rs`
  - `M/CoProducerClients.swift` → `co_producer/clients.rs`
  - `M/StandInFolders.swift` → `co_producer/stand_ins.rs`
  - `M/CoProducerMetrics.swift`, `M/MetricsCategory.swift`, `M/MetricsTicker.swift`, `M/StepWatch.swift` → `co_producer/metrics.rs`, `co_producer/ticker.rs`, and `document.rs` (`StepWatch`)
  - `M/CoProducerCommands.swift`'s rules (`:15-25,229-283,455-522,603-613`) and `M/CreativeCommands.swift` → `co_producer/commands.rs` and `creative.rs`
  - `M/CoProducerApproval.swift` and `M/CoProducerCommands.swift:616-809` → `co_producer/approval.rs`
  - `M/CoProducerCommands.swift:34-227,286-453,524-601` and `S/ControlChannel.swift`'s Co-Producer parts → `vizdaw-gpui/src/control/co_producer.rs`
  - `S/KeychainApprovalStore.swift`, `S/DarwinClientFacts.swift`, `S/VizDAWApp.swift:63-130` → `vizdaw-gpui/src/co_producer/{store_macos,facts_macos,live}.rs`, with Linux twins `store_linux.rs`, `facts_linux.rs`, `peer_linux.rs`
  - `S/CoProducerSettingsView.swift` → `vizdaw-gpui/src/settings_window/co_producer.rs`
  - `S/CoProducerApprovalSheet.swift` → `vizdaw-gpui/src/sheets/co_producer_approval.rs`
  - `S/MetricsProbe.swift` → `vizdaw-gpui/src/co_producer/probe.rs`
  - the badge (`E/LaneHeaderView.swift:196-207`, `S/ChannelStrip.swift:367-371`) → `vizdaw-gpui/src/co_producer_badge.rs`
- **App (`vizdaw-app`), pure and testable on the fake.** `co_producer::CoProducer` holds the settings, the time counting, the stand-ins, the approvals waiting (by document), the outward jobs and the starter in progress. The GPUI app owns one in `AppState`. Nothing in `vizdaw-app` runs a command: where Swift's `run` called `ControlCommands.run`, the app layer answers a decision and the GPUI layer acts on it.
- **GPUI.**
  - `control/co_producer.rs`: the second server's calls, through the same pump machinery as the developer channel. A `CallSource::tag()` keeps each server's deferred answers apart (Ruling 4).
  - `co_producer/`: the platform seams (support folder, socket sink, peer, client facts, approval store) and the time probe.
  - The Settings tab, the approval sheet and the badge.
- **The developer channel** gains `settings.co_producer`, `settings.co_producer_metrics`, `settings.delete_time_records`, `settings.co_producer_answer` and `automation.write`, through `control.rs`'s `app_wide` and `handle` (one additive arm each).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin; `core-ffi`, `core-control`, `platform-macos`, `vizdaw-mcp`, `vizctl`. New direct dependencies, each already in `Cargo.lock` or the registry (Ruling 5):
- macOS (`vizdaw-gpui`): `objc2-security` 0.3.2 (SecItem, SecCode, SecStaticCode), `objc2-core-foundation` 0.3.2, `libc` 0.2, and the `NSEvent` and `NSProcessInfo` features of the objc2 crates it already uses;
- Linux (`vizdaw-gpui`): `zbus` 5 (already built through `ashpd`) and `libc` 0.2.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md` (section 2a: "Co-Producer approvals are stored in the Mac Keychain (answer: the Secret Service password store on Linux)"; section 3: "Keychain for Co-Producer approvals … get a Rust seam with a Mac and a Linux implementation").
- Earlier plans whose rulings hold:
  - plan 8a (`docs/superpowers/plans/2026-11-14-co-producer-8a.md`): Rulings 3 (requests), 9 (the copy stamp), 10 (the switch, the socket, the off marker), 11 (the roles) and 13 (one stretch on the main thread);
  - plan 8b (`docs/superpowers/plans/2026-11-16-co-producer-8b.md`): Ruling 2 (Co-Producer's own things need no yes), Ruling 3 (colour and badge: 12 pt, `accent.accent`, at the end of the header's name row and beside the strip's name, "Added by Co-Producer"; sends and slots show none) and Ruling 11 (VizDAW's own approval: the flow, one sheet per document, identity, the sheet, a real press, the store, the Settings list and the test hook);
  - plans 8c–8e (`2026-11-16-co-producer-8c.md`, `-8d.md`, `-8e.md`): the chores, mixer edits and `automation.write` only through `co_producer.apply`; the one-call export; starter projects;
  - plan 8f (`2026-11-16-co-producer-8f.md`): Rulings 1 (the switch and Delete All), 3 (categories), 4 (block and sample lengths, steps and undos) and 6 (`co_producer.metrics`);
  - slice 10h Ruling 9 (the badge was left out; this slice adds it).
- **The owner's send rule (2026-11-18):** a Co-Producer bus's own send going to −∞ or being pointed elsewhere needs no ask. The core's preview decides `needs_yes`; the app adds no ask of its own.
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - commands `automation.write` (:236), `settings.co_producer`, `settings.co_producer_answer`, `settings.co_producer_metrics`, `settings.delete_time_records` (:359-362);
  - "Settings: Co-Producer" (:403);
  - the sheet "Co-Producer approval (`CoProducerApprovalSheet`)" (:426);
  - the alerts "Delete notes and copies?" and "Delete all time records?" (:448-449);
  - the manual-checks heading "Co-Producer, time coaching and close prompts (README 395-438)" (:491);
  - e2e `co_producer_over_mcp`, `co_producer_approval_over_mcp`, `co_producer_time_over_mcp` (:577, :579, :584);
  - the Linux gap "Co-Producer approvals are stored in the Mac Keychain" (:598).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `E/` = `app/Sources/VizDAWEditors/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files (all of each): `M/CoProducerSettings.swift`, `M/CoProducerClients.swift`, `M/CoProducerApproval.swift`, `M/CoProducerCommands.swift`, `M/CoProducerMetrics.swift`, `M/MetricsCategory.swift`, `M/MetricsTicker.swift`, `M/StepWatch.swift`, `M/StandInFolders.swift`, `M/SupportFolder.swift`, `M/CreativeCommands.swift`, `S/CoProducerSettingsView.swift`, `S/CoProducerApprovalSheet.swift`, `S/KeychainApprovalStore.swift`, `S/DarwinClientFacts.swift`, `S/MetricsProbe.swift`; and `S/VizDAWApp.swift:63-130,463-490`, `S/ControlChannel.swift:15-30,72-101,115-145,155-230,395-425`, `E/LaneHeaderView.swift:194-208`, `S/ChannelStrip.swift:360-372`, `M/AppIcon.swift:53-66`.
  - The tests: `T/CoProducerSettingsTests.swift`, `T/CoProducerClientsTests.swift`, `T/CoProducerApprovalTests.swift`, `T/CoProducerCommandsTests.swift`, `T/CoProducerMetricsTests.swift`, `T/MetricsCategoryTests.swift`, `T/MetricsTickerTests.swift`, `T/StepWatchTests.swift`, `T/StandInFoldersTests.swift`, `T/CreativeCommandsTests.swift`.
  - The Swift e2e is `crates/vizctl/tests/e2e.rs`: `McpProc` and its helpers (:5086-5293), `co_producer_over_mcp` (:5295-5510), `co_producer_approval_over_mcp` (:5717-5932), `co_producer_time_over_mcp` (:7198-7367).
  - The README's manual steps are `app/README.md` 334–367 (:2839-2940) and 395–438 (:3038-3196).
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10j that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes U+2014 in "<name> — team …" (`M/CoProducerSettings.swift:193,198`), U+00B7 in " · " (same lines), U+203A in "Settings › Co-Producer" (`M/CoProducerApproval.swift:189`), U+2026 in "Delete…" and "Delete All Time Records…" (`S/CoProducerSettingsView.swift:103,128`), and the straight quotes in `"<song>"` and `"<label>"` (`M/CoProducerApproval.swift:168-171`).
  - The UI says "track", never "lane".
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10l test must pass there.
- **No brand names.** No vendor, DAW, AI-service or brand names in repo or UI text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI, and the AI service Swift's copy named). Licence notices are exempt.
  - Swift's four sentences that name the AI service are reworded with "your assistant" (Ruling 6). Grep every new file for the service's name before each commit; only the commit trailers may hold it.
  - "Keychain" appears only in macOS code and its comments, as Swift's did. No UI string names it; Swift's user-facing text never did. The Linux code and UI say "Secret Service" only in comments.
  - "Show in Finder" and "this Mac" are macOS platform facts. Off macOS they are `plugin_manager::REVEAL`'s "Show in Files" and "this computer" (Ruling 6).
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  CARGO_BUILD_JOBS=4 perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then run each of these under the alarm, in this order:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Linux-only code compiles only on Linux.** `store_linux.rs`, `facts_linux.rs` and `peer_linux.rs` are behind `#[cfg(target_os = "linux")]`; the Mac's clippy does not see them. Keep them thin: every parser and rule they use lives in a module built on both platforms, with its tests. The controller's PR run is the Linux compile; a red Linux clippy goes back to the task.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan -p vizdaw-mcp` (this slice adds `vizdaw-mcp`), then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - **No test touches the real Keychain or Secret Service.** App and GPUI tests use `MemoryApprovalStore`. The e2e launches with `VIZDAW_TEST_HOOKS=1`, which makes the app use `MemoryApprovalStore` (`S/VizDAWApp.swift:108-109`). A test of the live stores' pure parts never calls them.
  - No test makes a `Metrics` folder outside a temp folder. `CoProducerMetrics` takes its `open` and `make_private` as closures; tests pass fakes.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. The badge is drawn, not copied (Ruling 7).
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01QPzFTS3DgR5v1Njo5p5jh7
  ```
- **Seams:** no app or GPUI unit test opens a real session, a real socket's peer facts, or the disk outside a temp folder.
  - `FakeSession` (Task 3) scripts every Co-Producer call and logs it in `calls()` as `co_producer_enter(<stamp>)`, `co_producer_leave`, `co_producer_begin(<name>)`, `co_producer_end`, `co_producer_take(<token>,<n> commands,<approval>)`, `co_producer_forget(<token>)`, `co_producer_note(<text>)`, `co_producer_file(<path>)`, `run_creative(<id>)` and so on: one entry per call, named as the method. Reads (`co_producer_request`, `co_producer_pending`, `project_id`) are not logged.
  - `FakeClientFacts` (Task 1) answers scripted `CodeFacts` by audit token and pid. `FakePress` (Task 8) answers scripted `PressFacts`. `FakeSink` (Task 1) records `start`, `stop` and `mark_off`. `FakeRecorder` (Task 2) records samples, steps, undos and menus.
- **The owner's rule.** No app code asks for a yes that the core's preview did not ask for. The sheet opens only when `co_producer_pending` answers `needs_yes: true` (`M/CoProducerCommands.swift:682-684`). Task 6 pins it.
- **One stretch (8a Ruling 13).** Every Co-Producer command that is not a read runs between `co_producer_enter` and `co_producer_leave`, on the UI thread, in one synchronous stretch: no `cx.spawn`, `cx.defer`, `await` or nested window update in between. A leave runs even when the command fails (Swift's `defer`).
- **No pane leaks (10e Outcome 5).** Every Co-Producer call acts on the document its `window` names (`target(window)`), else on the key document, as Swift's `ControlWindows.document` did. The approval sheet shows on that document's window and answers for that document only. Each path has a two-document test (Tasks 4, 6 and 8).
- **No per-frame writes or reads (10e Outcome 6).** Render only reads. The Settings tab reads the copies, stand-ins, approvals and overview when it shows (Swift's `onAppear`, `S/CoProducerSettingsView.swift:65-70`) and after its own buttons, never per frame. The probe samples on its own timer.
- **No wall-clock timing in tests.** GPUI tests advance with `run_until_parked` and a fake clock (`CoProducer::now` is a closure; the ticker takes `ms`). The e2e waits on state with a deadline (`wait_for_state`, `wait_for_path`, up to `WAIT_MS`); its only sleeps are Swift's own playing time in `co_producer_time_over_mcp`.
- **The look:** theme tokens only. The tab follows the Plug-ins tab's form (`settings_window/plugins.rs`): `switch`, `caption`, `form_row`, `section`, `super::keys::button`. The sheet takes `sheet_host`'s card. The badge uses `t.accent`. `no_source_file_keeps_a_colour_literal` stays green.
- **Parallel slice 10k is implemented at the same time in another worktree.** Keep edits to these shared files small and additive, beside the 10j arms, and touch nothing else in them:
  - `crates/vizdaw-app/src/commands.rs` (the `pub use` lines and routing arms only)
  - `crates/vizdaw-app/src/session.rs` and `testing.rs` (new methods at the end of the trait, the impl and the fake)
  - `crates/vizdaw-gpui/src/menus.rs` (`routed` and the Linux menu bar hook of Task 9)
  - `crates/vizdaw-gpui/src/control.rs` (Task 6's listed edits only), `shell.rs` (the sheet's put-up in the observer) and `app_state.rs` (one field and its init)
  - `crates/vizctl/tests/e2e_gpui.rs` (helpers and tests appended at the end of the file only)
  - the parity checklist, `docs/testing/manual-checks.md` (M37 and L43 only; 10k takes M36 and L42) and `docs/feature-backlog.md` (one row struck through, new rows appended)
- **Out of scope** (Ruling 1):
  - the other six Co-Producer MCP e2e (`co_producer_librarian_over_mcp`, `co_producer_chores_over_mcp`, `co_producer_mixer_over_mcp`, `co_producer_creative_over_mcp`, `release_fixes_over_the_channel`, `co_producer_import_midi_is_refused`): a later slice, backlog row;
  - Co-Producer writing notes (owner, 2026-11-16: 27.1.0 backlog row, unchanged);
  - `vizdaw-mcp`'s own texts that say "Mac" (its tool descriptions): backlog row.
- **Review pace:** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to the backlog.

## Review Focus

1. **A program skips the composer's yes.** Each of these applies nothing, and the call is answered "The composer did not allow this in VizDAW." (`M/CoProducerCommands.swift:651`):
   - an Allow press whose `PressFacts` are not a real press: no event, another process's event, another window's, a stale one, or a press delivered by the control channel's `ui.click` (`control::is_channel_click()`);
   - Return or Esc on the sheet (both are Don't Allow);
   - the sheet left 10 minutes (`VIZDAW_APPROVAL_WAIT_MS` with test hooks), a hand edit while it is open, the caller gone, the switch turned off, the document closed, or quit.

   Tests: `is_real_press_refuses_synthesized_input`, `apply_without_the_click_is_refused` (Task 4); `a_stale_sheet_is_a_no` and `a_channel_click_never_allows` (Task 8).
2. **The approval reaches the wrong song.** With two documents and B key, an apply for A shows the sheet on A's window, and Allow on it applies to A only. A second apply for A while A's sheet is open is `busy` "VizDAW is already asking the composer about another change." (`:652`), and one for B opens B's own.

   Tests: `the_sheet_shows_on_its_own_document` (Task 8) and `one_sheet_per_document` (Task 6).
3. **Approvals that are not the composer's.** A forged `client` label never makes a known identity. A known caller never matches an unverified approval with the same path and label, or the reverse. An unreadable store reads as none, so VizDAW asks. Under test hooks the app never builds the Keychain or Secret Service store. With no Secret Service running, the Linux store loads none and its save fails without a crash, so VizDAW keeps asking.

   Tests: `forged_client_info_is_only_a_label`, `the_kinds_never_cross`, `an_unreadable_store_asks` (Task 1); `test_hooks_keep_approvals_in_memory` and `a_missing_secret_service_is_no_approvals` (Task 5).
4. **Time counting writes while off, or keeps writing.** With the switch off, no recorder exists and no `Metrics` folder is made, and the probe's timer and observers are gone. Delete All Time Records over the channel opens no alert. Turning counting off drops the open block.

   Tests: `nothing_is_counted_while_off`, `turning_off_drops_the_open_block` (Task 2); `the_probe_stops_with_the_switch` (Task 9); `delete_over_the_channel_asks_nothing` (Task 7).
5. **Requests left open.** Turning the switch off, or quitting, ends every open request and makes every open sheet a no. A request idle for 5 minutes ends, but not while its document's sheet is open. A Co-Producer command that fails still leaves (`co_producer_leave` is in `calls()` after it).

   Tests: `turning_off_stops_and_closes_requests`, `idle_tidy_ends_only_idle_requests` and `a_failed_command_still_leaves` (Task 6).

---

### Task 1: The switch, approvals and unsaved songs in the app

**Files:**
- Create: `crates/vizdaw-app/src/co_producer/mod.rs`, `co_producer/settings.rs`, `co_producer/clients.rs`, `co_producer/stand_ins.rs`
- Modify: `crates/vizdaw-app/src/lib.rs` (`pub mod co_producer`); `crates/vizdaw-app/src/testing.rs` (append `FakeClientFacts`, `FakeSink`)
- Test: `crates/vizdaw-app/tests/co_producer_settings.rs` (new)

**Interfaces:**
- Consumes: `Prefs::{raw, set_raw}`, `interchange_commands::{merge_date, local_offset}` (the local day), `alerts::error_message`, `vizdaw_ffi::{CopiesSizeRow, stand_ins::StandIn, VizError}`.
- Produces:
  - **`settings.rs`** (ports `M/CoProducerSettings.swift`, `M/SupportFolder.swift`):
    - constants: `KEY = "coProducer"` (the GPUI prefs key for Swift's "VizDAW.coProducer", `:26`), `SOCKET_NAME = "co-producer.sock"` (`:27`), `OFF_MARKER = "co-producer.off"` (`S/VizDAWApp.swift:71`), `IDLE_MS: u64 = 300_000` (`:29`), `ON_SENTENCE`, `OFF_SENTENCE` (Ruling 6's rewording of `:30-31`), `APPROVALS_TITLE = "Apps that may change songs without asking"` (`:165`), `APPROVALS_EMPTY = "None. VizDAW asks before every change."` (`:166`), `APPROVAL_WAIT = Duration::from_secs(600)` (`M/CoProducerCommands.swift:649`).
    - `pub trait CoProducerSink { fn start(&mut self, path: &Path) -> Option<String>; fn stop(&mut self); fn mark_off(&mut self, off: bool); }` (`:9-17`).
    - `pub struct CoProducerSettings` with `pub fn new(prefs: &Prefs, support_dir: PathBuf, sink: Box<dyn CoProducerSink>, facts: Box<dyn ClientFacts>, approvals: Box<dyn ApprovalStore>, env: HashMap<String, String>) -> Self` (`:69-84`: on when the key is `true`, else `mark_off(true)`).
    - `set_on(&mut self, want: bool, prefs: &mut Prefs) -> bool` (`:93-110`): answers true when it turned off (the caller then ends every request and sheet, Swift's `didTurnOff`). `quit(&mut self) -> bool` (`:114-120`).
    - `on()`, `problem() -> Option<&str>` ("Co-Producer could not start: <why>", `:126`), `status() -> &'static str` (`:90`), `socket_path() -> PathBuf` (`:87`), `support_dir()`.
    - `read_copies(&mut self, sizes: impl IntoIterator<Item = Result<CopiesSizeRow, VizError>>)` over the open saved documents (`:138-147`; errors skipped) and `copies_line() -> String`: "Saved copies in open projects: <n> (<x.x> MB)" (`:150-153`).
    - `test_hooks() -> bool` (`VIZDAW_TEST_HOOKS == "1"`, `:170`) and `approval_wait() -> Duration` (`:174-180`: with test hooks, `VIZDAW_APPROVAL_WAIT_MS` when at most the full wait, never under 1000 ms).
    - `read_approvals(&mut self)`, `approval_rows() -> &[ApprovalRow]`, `revoke(&mut self, key)`, `revoke_all(&mut self)`, `grant(&mut self, a: StandingApproval)` (`:183-218`). `pub struct ApprovalRow { pub id: String, pub text: String, pub accessibility: String }`; the dates are the local day of `granted` as "yyyy-MM-dd".
    - `pub(crate) identities: HashMap<String, ClientIdentity>`, emptied on every on and off (`:64,105,118,123`).
    - `pub fn support_path(env: &HashMap<String, String>) -> Option<PathBuf>` (`:225-231`; Ruling 3): `VIZDAW_SUPPORT_DIR` when absolute, else `$HOME/Library/Application Support/VizDAW` on macOS and `$HOME/.local/share/vizdaw` elsewhere.
    - `pub fn make_private(dir: &Path) -> Option<String>` (`M/SupportFolder.swift:9-21`): creates it, refuses "the folder <path> belongs to another user", sets 0700; an error is `error_message`.
  - **`clients.rs`** (ports `M/CoProducerClients.swift`): `CodeFacts` (`:7-50`, with `cdhash: Option<Vec<u8>>`, `app_bundle: Option<PathBuf>`), `pub trait ClientFacts` (`:54-64`, `peer(&self, audit_token: &[u32]) -> Option<CodeFacts>`), `NoClientFacts`, `pub enum ClientIdentity { Known { key, team, identifier, name }, Unverified { key, path, label: Option<String> }, Unknown }` with `key()`, `kind()`, `path()` and `decide(peer: Option<&PeerRow>, label: Option<&str>, facts: &dyn ClientFacts) -> ClientIdentity` (`:76-169`, `MAX_CHAIN = 32`, `clean_launch`), `StandingApproval` (serde, sorted keys, `granted` as seconds since 1970) with `decode_all(&[u8])` and `encode_all`, `standing_approval_for` (`:214-221`), `pub trait ApprovalStore { fn load(&self) -> Vec<StandingApproval>; fn save(&self, all: &[StandingApproval]) -> Result<(), String>; }` and `MemoryApprovalStore` (bytes behind a `Mutex`, so bad bytes read as none, `:232-241`).
    - Also the pure parsers the live facts use (Ruling 8): `parse_proc_args(bytes: &[u8]) -> Vec<String>` (`S/DarwinClientFacts.swift:121-141`), `parse_proc_stat(text: &str) -> Option<(i32, u64)>` (Linux `/proc/<pid>/stat`: the parent, field 4, and the start time, field 22, read after the last `)`), and `parse_nul_list(bytes: &[u8]) -> Vec<String>`.
  - **`stand_ins.rs`** (ports `M/StandInFolders.swift`): `StandInFolders::new(support_dir, open_ids: Box<dyn Fn() -> Result<Vec<String>, VizError>>)`, with `list` and `delete` as replaceable boxed closures defaulting to `vizdaw_ffi::stand_ins::{list_stand_ins, delete_stand_ins}`; `folder()` (`:37-39`), `refresh()`, `line() -> Option<String>` (`:57-62`), `confirm_message()` (`:65-68`), `delete_all()` (`:71-88`), `problem()`, and `pub confirming: bool`.
    - `pub fn byte_count_file(bytes: u64) -> String` (Ruling 9): Foundation's file style, decimal units.
- [ ] **Step 1: Write the failing tests** in `co_producer_settings.rs`. Port each by name, with every assertion:
  - `T/CoProducerSettingsTests.swift`: `off_by_default_and_persists` (`:26-53`), `a_failed_start_says_why_and_stays_off` (`:55-72`), `a_damaged_setting_reads_as_off` (`:74-83`), `the_support_folder_is_vizdaw_mcps` (`:85-94`, with the Linux default on Linux) and `the_copies_line_counts_open_saved_projects` (`:96-111`).
  - `T/CoProducerClientsTests.swift`, all eight: `a_signed_host_is_known` (`:26-38`), `unverified_parents_are_never_known` (`:40-141`), `nobody_it_can_name_is_unknown` (`:143-157`), `forged_client_info_is_only_a_label` (`:159-175`), `the_kinds_never_cross` (`:177-221`), `revoked_approval_asks_again` (`:223-272`), `an_unreadable_store_asks` (`:274-280`) and `approvals_round_trip_as_json` (`:282-304`).
  - `T/StandInFoldersTests.swift`, all five (`:17-66`), with `byte_count_file(2_000_000)` = "2 MB" for Swift's formatter call.

  New:
  - `the_approval_rows_read_as_swifts`: a verified row reads "Synth Host — team ABCDE12345 · com.example.host · since 2026-11-16"; an unverified one "e2e — unverified · /usr/bin/node · since 2026-11-16", accessibility "e2e, unverified, /usr/bin/node, since 2026-11-16". A path with U+202E shows a space there (`CoProducerApprovalSheetModel.shown`, Task 4's `shown`; define it here in `clients.rs` and re-export).
  - `byte_count_reads_as_foundations`: 0 "Zero KB", 1 "1 byte", 9 "9 bytes", 12_345 "12 KB", 1_500_000 "1.5 MB", 2_000_000 "2 MB", 1_234_567_890 "1.23 GB".
  - `proc_parsers_read_what_the_os_writes`: `parse_proc_args` on a `KERN_PROCARGS2` buffer (argc 2, "/bin/x", NUL padding, "x", "--a", "HOME=/h") answers `["x", "--a", "HOME=/h"]`; `parse_proc_stat("4242 (a) b) S 17 …")` answers the parent 17 and field 22's start time; `parse_nul_list(b"a\0b\0\0")` is `["a", "b"]`.
  - `make_private_refuses_and_sets_0700`: a temp folder becomes 0700. (The other-user branch is read from `metadata().uid()`; no test makes another user's folder.)
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test co_producer_settings`. Expected: FAIL (no `co_producer` module).
- [ ] **Step 3: Implement.** Port in Swift's order. `decide` treats a missing fact as not verified; it never trusts a label.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the switch, approvals and unsaved songs in the app`.

### Task 2: Time counting in the app

**Files:**
- Create: `crates/vizdaw-app/src/co_producer/metrics.rs`, `co_producer/ticker.rs`
- Modify: `crates/vizdaw-app/src/document.rs` (`StepWatch` and `take_steps`); `crates/vizdaw-app/src/testing.rs` (append `FakeRecorder`)
- Test: `crates/vizdaw-app/tests/co_producer_metrics.rs` (new)

**Interfaces:**
- Consumes: `vizdaw_ffi::metrics::{MetricsRecorder, MetricsClockRow, MetricsSongRow, MetricsCategoryRow, MetricsSummaryRow, MetricsOverviewRow, metrics_summary, metrics_overview, metrics_delete_all}`, Task 1's `make_private`, `interchange_commands::{merge_date, local_offset}`.
- Produces:
  - **`metrics.rs`** (ports `M/CoProducerMetrics.swift`, `M/MetricsCategory.swift`):
    - `pub trait MetricsRecording` (`:9-21`), implemented for `MetricsRecorder`.
    - `CoProducerMetrics::new(prefs: &Prefs, support_dir, env, make_private: Box<dyn Fn(&Path) -> Option<String>>, open: Box<dyn Fn(&Path, u64, u64) -> Result<Arc<dyn MetricsRecording>, VizError>>) -> Self` (`:106-118`), with `KEY = "coProducerMetrics"`, `LABEL = "Count where my time goes"` (`:68`), `CAPTION` (Ruling 6's rewording of `:69-70`), `BLOCK_MS = 60_000`, `SAMPLE_MS = 5_000` (`:73-74`).
    - `set_on(&mut self, want, prefs)`, `delete_all(&mut self) -> bool` (`:138-153`), `quit()`, `refresh_overview()`, `overview()`, `overview_line()` (`:170-174`: "Time records: <1 song|n songs> since <day>, <duration> in all." or "No time records."), `duration(seconds) -> String` (`:177-182`), `timing(env) -> (u64, u64)` (`:186-191`: (2000, 200) only with `VIZDAW_METRICS_FAST=1` and `VIZDAW_SUPPORT_DIR` set), `clock(unix_ms: u64) -> MetricsClockRow` (local "yyyy-MM-dd"), `read(&self, days: Option<u32>, song_id: Option<String>) -> Result<(bool, MetricsSummaryRow), VizError>` (`:203-208`, flushing first), `recorder() -> Option<Arc<dyn MetricsRecording>>`, `problem()`, `pub confirming_delete: bool`, and `now: Box<dyn Fn() -> u64>` (unix ms).
    - Its errors are `error_message` under the title "Time records" (`:148,226,237`); a failed start is "Time counting could not start: <why>" (`:212`).
    - `pub struct MetricsContext { recording, playing, app_active, seconds_since_input: Option<f64>, window: Option<MetricsWindow>, notes_editor: bool, pencil: bool, step_entry: bool }` and `pub enum MetricsWindow { Document, Editor, Mixer, Plugin, MediaPool, ModifyPanel, Settings, PluginManager, Other }`; `classify(&MetricsContext) -> Option<MetricsCategoryRow>` (`M/MetricsCategory.swift:43-61`, `IDLE_SECONDS = 90.0`; `notes_editor` is Swift's "detail is the piano roll or the drum grid").
  - **`ticker.rs`** (ports `M/MetricsTicker.swift`): `MetricsTicker::new(sample_ms)`, `input`, `seconds_since_input`, `due`, `menu_began`, `menu_chose`, `menu_ended -> Option<(u64, Option<String>)>`.
  - **`document.rs`**: `pub enum StepEvent { NewStep(String), Undo, Redo }` and `StepWatch::observe(step, undo_label) -> Option<StepEvent>` (`M/StepWatch.swift`). `DocumentModel` gains a private `StepWatch` fed in `apply` (`:373`), a `watch_steps: bool` (off by default: nothing is kept while counting is off) and `pub fn take_steps(&mut self) -> Vec<StepEvent>`.
- [ ] **Step 1: Write the failing tests** in `co_producer_metrics.rs`. Port each by name, with every assertion:
  - `T/CoProducerMetricsTests.swift`, all nine (`:67-230`): `nothing_is_counted_while_off`, `turning_on_opens_and_persists`, `turning_off_drops_the_open_block`, `a_failed_start_says_why`, `delete_all_clears_then_deletes`, `fast_timing_only_for_tests`, `fast_timing_opens_fast`, `clock_is_local_days`, `overview_line_reads`.
  - `T/MetricsCategoryTests.swift`: `every_rule_in_order` (`:14-67`).
  - `T/MetricsTickerTests.swift`, all four (`:10-67`).
  - `T/StepWatchTests.swift`: `steps_undos_and_redos_are_told` (`:9-31`) and `documents_forward_their_steps` (`:33-73`), the second through `watch_steps` and `take_steps` on a `demo_fake()` model.

  New: `steps_are_kept_only_while_watched`: with `watch_steps` false, three edits leave `take_steps()` empty.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test co_producer_metrics`. Expected: FAIL.
- [ ] **Step 3: Implement.** `MetricsRecorder` is `Arc`ed by the core; the trait object is `Arc<dyn MetricsRecording>`.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: time counting in the app`.

### Task 3: The session seams, the command rules and `automation.write`

**Files:**
- Create: `crates/vizdaw-app/src/co_producer/commands.rs`, `crates/vizdaw-app/src/creative.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs` (`pub mod creative`);
  - `crates/vizdaw-app/src/session.rs` (shared): `DocSession` gains, at the end, one forward per core call: `co_producer_begin`, `co_producer_set_stamp`, `co_producer_set_asked`, `co_producer_end`, `co_producer_request`, `co_producer_enter`, `co_producer_leave`, `co_producer_idle`, `co_producer_preview`, `co_producer_pending`, `co_producer_take`, `co_producer_forget`, `co_producer_notes`, `co_producer_note`, `co_producer_file`, `co_producer_export_folder`, `co_producer_export_plan`, `co_producer_drop_export`, `co_producer_params`, `co_producer_starter`, `co_producer_midi_notes`, `co_producer_automation`, `run_creative`, with the core's signatures (`core-ffi/src/session.rs:4999-5556`, `session/co_producer_*.rs`);
  - `crates/vizdaw-app/src/testing.rs` (shared): `FakeSession` scripts each (`set_co_producer_request`, `set_pending(Result<PreviewRow, VizError>)`, `set_co_producer_error(method, VizError)`, `set_idle(Option<String>)`) and logs each as the Global Constraints say;
  - `crates/vizdaw-app/src/commands.rs` (shared): `run_in` routes `creative::IDS` to `creative::run` (one arm, beside the `TAKE_COMMANDS` arm).
- Test: `crates/vizdaw-app/tests/co_producer_commands.rs` (new), `crates/vizdaw-app/tests/creative.rs` (new)

**Interfaces:**
- Consumes: Tasks 1–2 (`CoProducerSettings`, `CoProducerMetrics`, `StandInFolders`); `commands::{Ran, ran, check_names, from_viz}`; `editor::GESTURE_OPEN`; `core_control::registry::{self, ArgValue}`.
- Produces:
  - **`co_producer/mod.rs`**: `pub struct CoProducer { pub settings: CoProducerSettings, pub metrics: CoProducerMetrics, pub stand_ins: StandInFolders, pub outward_jobs: HashMap<DocId, BTreeSet<u64>>, pub starter: Option<DocId>, pub now: Box<dyn Fn() -> u64> }`.
  - **`co_producer/commands.rs`** (ports `M/CoProducerCommands.swift`'s rules):
    - constants with citations: `SETTING`, `OPEN_COPY`, `METRICS_SETTING`, `DELETE_TIME_RECORDS`, `ANSWER_HOOK` (`:15-20,657`), `NO_WINDOW` "No such VizDAW window (see state.get windows)." (`:22-23`), `NOT_RUN` "not run (an earlier command failed)" (`:25`), `HOST_BUSY` "a plugin call is running on the main thread; try again" (`:41`), `NO_DOCUMENT` "No document is open." (`:516`), `CANNOT_CALL` "Co-Producer cannot make that call." (`:179`), `STARTER_BUSY` "A starter project is being made." (`:528`), `STARTER_NOT_OBJECT` (`:547`), `NO_NEW_SONG` "No new song was made." (`:557`), `NEW_SONG_CLOSED` "the new song closed" (`:589`), `NEW_SONG_NO_WINDOW` "the new song's window did not appear within 30 s" (`:600`), `STARTER_WINDOW_WAIT = 30 s` (`:530`).
    - `refused_in_26(id, args) -> bool` (`:251-260`), `changes_work(id, args) -> bool` (`:236-276`, from the registry's chore, mixer-edit, group and VCA lists; `mixer.new_bus` only with `strip`, a new group or VCA only with `strips`, `track.new_plugin_instrument` never), `outward_path(id, args) -> Option<String>` (`:231-234,280-283`), `stamp(unix_secs, offset) -> String` ("yyyy-MM-dd HH-mm", `:456-463`), `starter_title(spec) -> Option<String>` (`:606-613`), `failure(e: &VizError) -> ControlError` (`:511-514`: `Busy` is `busy` with its message, anything else `failed` with `error_message` under the title "Co-Producer"), `written(job: &JobRow, bounce_files: Option<Vec<String>>) -> Vec<String>` (`:313-317`, each once).
    - `pub fn run_app_wide(id, args, co: &mut CoProducer, prefs: &mut Prefs) -> Option<Result<Ran, ControlError>>` (`:467-494`): `settings.co_producer {on}` (else `invalid_params` "settings.co_producer: `on` is true or false"; a failed start is `failed` with the problem, or "Co-Producer could not start."); `settings.co_producer_metrics {on}` (the same, "Time counting could not start."); `settings.delete_time_records` (no alert asks: `failed` with the problem, or "The time records could not be deleted."). `None` for any other id. When `set_on` answers that it turned off, the caller ends every request (Task 6's `tidy(all)`).
  - **`creative.rs`** (ports `M/CreativeCommands.swift`): `IDS = ["automation.write"]`, `TITLE = "Write Automation"` (`:16-20`), `pub fn run(id, args, doc: &mut DocumentModel) -> Result<Ran, ControlError>` (`:25-35`): a gesture is `unavailable` `GESTURE_OPEN`; then one `run_creative`, its snapshot applied, the status "Write Automation"; a refusal is `failure(e)`. The arguments go to the core as given (the core checks them).
- [ ] **Step 1: Write the failing tests.**
  - `creative.rs`: port `T/CreativeCommandsTests.swift`'s four by name (`:31-…`): `creative_edits_run_through_one_call`, `a_refused_creative_edit_is_failed_or_busy`, `a_gesture_stops_the_creative_edit`, `hostile_arguments_go_to_the_core_as_given`.
  - `co_producer_commands.rs`, porting from `T/CoProducerCommandsTests.swift` the tests that need no window: `stamp_is_local_minutes` (`:835-845`), `setting_and_open_copy_commands_refuse_bad_input` (`:847-880`, its setting half: open-copy is S7's), `time_settings_over_the_developer_channel` (`:1292-1337`), `co_producer_import_onto_a_track_is_refused` (`:1149-1171`, as `refused_in_26`), `fixes_changes_are_refused_on_command_run` (`:1173-1194`, as `changes_work`), `empty_groups_and_vcas_are_adds` (`:341-363`, as `changes_work`).

  New:
  - `every_seam_reaches_the_fake`: each new `DocSession` method on a `demo_fake()` logs its `calls()` entry once.
  - `the_switch_over_the_channel_starts_and_stops`: `run_app_wide("settings.co_producer", {on: true})` calls the `FakeSink`'s `start` with `<support>/co-producer.sock` and `mark_off(false)`; `{on: false}` calls `stop` and `mark_off(true)`, and answers that requests must end.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test co_producer_commands --test creative`. Expected: FAIL.
- [ ] **Step 3: Implement.** Take the registry's lists from `core_control::registry` (one source), not a copy.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the session seams, command rules and automation.write`.

### Task 4: VizDAW's own approval in the app

**Files:**
- Create: `crates/vizdaw-app/src/co_producer/approval.rs`
- Modify: `crates/vizdaw-app/src/document.rs`: `DocumentModel` gains `pub co_producer_approval: Option<ApprovalSheetModel>`; `co_producer/mod.rs`: `CoProducer` gains `pub waiting: HashMap<DocId, ApprovalWait>`.
- Test: `crates/vizdaw-app/tests/co_producer_approval.rs` (new)

**Interfaces:**
- Consumes: Tasks 1 and 3; `vizdaw_ffi::co_producer::{PlannedRow, PreviewRow, ChangeItemRow, CoProducerApproval}`, `vizdaw_ffi::control::PeerRow`.
- Produces (ports `M/CoProducerApproval.swift` and `M/CoProducerCommands.swift:616-809`):
  - `pub enum ApprovalAnswer { Allow { always: bool, confirmed: bool }, Deny }` (`:9-12`); `pub struct PendingApproval { doc: DocId, identity: ClientIdentity, label: Option<String>, items: Vec<ChangeItemRow> }` (`:15-29`).
  - `pub enum PressKind { LeftMouseUp, KeyDown, KeyUp, Other }`; `pub struct PressFacts { kind: Option<PressKind>, key_code: Option<u16>, in_sheet_window: bool, source_pid: i64, own_pid: i64, age: f64 }` (`:49-73`); `PRESS_KEYS = [49, 36]`, `MAX_PRESS_AGE = 3.0` (`:77,81`); `is_real_press(&PressFacts) -> bool` (`:91-99`).
  - `pub struct ApprovalSheetModel` (`:117-247`): `pending`, `song`, `step: ApprovalStep { Ask, Warning }`, `always: bool`, `refused_press: Option<String>`; `TITLE` (`:146`), `warning()` (`:147-148`, Linux rewording per Ruling 6), `UNKNOWN_LINE` (`:149`), `REFUSED_LINE` (`:134`), `MAX_LINES = 40` (`:138`), `app()`, `app_name(&PendingApproval)` (`:157-163`), `message()` (`:166-172`), `lines()` (`:175-179`, "and <n> more"), `offers_always()`, `verifies()`, `always_label()` ("Always allow <App>", `:187`), `always_line()` (`:188-190`), `pub fn shown(text) -> String` (`:195-206`, from Task 1); and the presses as answers rather than callbacks: `allow(real_press) -> Option<ApprovalAnswer>`, `deny() -> ApprovalAnswer`, `cancel_warning()`, `allow_anyway(real_press) -> Option<ApprovalAnswer>` (`:210-246`).
  - `pub struct ApprovalWait { pub token: String, pub plan: Vec<PlannedRow>, pub doc: DocId, pub stamp: String, pub pending: PendingApproval, pub version: u64, pub started_ms: u64, pub wait: Duration, pub outcome: Option<Result<Value, ControlError>> }` (`:621-645`).
  - `pub enum Approve { Run(CoProducerApproval), Wait }` and `pub fn approve(co: &mut CoProducer, doc: &mut DocumentModel, doc_id: DocId, token, plan, stamp, client: Option<&str>, peer: Option<&PeerRow>) -> Result<Approve, ControlError>` (`:677-703`): `busy` `ASKING_ALREADY` when one waits; a bad token or a preview with no `needs_yes` is `Run(None)`; a standing approval for the caller's identity is `Run(Standing)`; else the wait is kept and `doc.co_producer_approval` set, and it answers `Wait`.
  - `identify(co, peer, client) -> ClientIdentity` (`:706-713`, cached by "<conn>\n<label>").
  - `pub enum Respond { Apply(ApprovalWait), Refused(&'static str), Denied }` and `respond(co, doc_id, answer, doc: Option<&mut DocumentModel>) -> Respond` (`:717-753`): `NO_APPROVAL_WAITING`, `CANNOT_NAME` for an unknown caller's Always, `CONFIRM_FIRST` (and the step goes to `Warning`) for an unverified one without `confirmed`, the grants (`signed:`/`unverified:` keys). `Apply` takes the wait out; the caller runs the stretch with `CoProducerApproval::Sheet` and sets `outcome`.
  - `refuse(co, doc_id, doc: Option<&mut DocumentModel>)` (`:758-767`: the outcome `failed` `NOT_ALLOWED`, `co_producer_forget(token)`, the sheet cleared), `refuse_all(co, store)` (`:770-772`), `check_approvals(co, store, now_ms, caller_waiting: impl Fn(DocId) -> bool)` (`:777-785`: out of time, a version change, the caller gone, the document gone, or the switch off).
  - `answer_hook(co, args, doc_id: Option<DocId>, doc) -> Result<(Value, Option<ApprovalWait>), ControlError>` (`:790-808`): `not_allowed` "test hook" without test hooks; `invalid_params` "settings.co_producer_answer: `allow` is true or false"; `failed` `NO_APPROVAL_WAITING`; `not_allowed` with `respond`'s refusal; else `ControlResult::CoProducerApprovalAnswered`'s JSON and the wait to apply.
  - Strings (`:651-655`): `NOT_ALLOWED`, `ASKING_ALREADY`, `NO_APPROVAL_WAITING`, `CONFIRM_FIRST`, `CANNOT_NAME`.
- [ ] **Step 1: Write the failing tests** in `co_producer_approval.rs`. Port `T/CoProducerApprovalTests.swift`, all eight, by name and assertion: `apply_without_the_click_is_refused` (`:102-185`), `always_allow_needs_the_warning_when_unverified` (`:187-261`), `the_sheet_says_who_asks` (`:263-290`), `no_sheet_without_a_waiting_yes` (`:292-347`), `is_real_press_refuses_synthesized_input` (`:349-389`), `a_refused_press_says_so` (`:391-416`), `host_paths_are_shown_clean` (`:418-450`), `the_answer_hook_needs_the_launch_flag` (`:452-524`). Where Swift's test ran the stretch, assert the decision (`Run(Sheet)`, `Run(Standing)`, `Run(None)`), and the stretch's own effect is Task 6's test.

  New:
  - `a_wait_is_per_document`: a wait on A answers `busy` `ASKING_ALREADY` for A and `Wait` for B; `check_approvals` with A's version moved refuses A only (A's fake logs `co_producer_forget(<token>)`; B's logs none).
  - `the_switch_off_refuses_every_wait`: two waits; `refuse_all` sets both outcomes to `NOT_ALLOWED` and clears both models.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test co_producer_approval`. Expected: FAIL.
- [ ] **Step 3: Implement.** `approve` reads `co_producer_pending` before anything; it never takes the token.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: VizDAW's own approval in the app`.

### Task 5: The platform seams: support folder, socket, peer, facts and the approval stores

**Files:**
- Create: `crates/vizdaw-gpui/src/co_producer/mod.rs`, `co_producer/live.rs`, `co_producer/facts_macos.rs`, `co_producer/store_macos.rs`, `co_producer/facts_linux.rs`, `co_producer/store_linux.rs`, `co_producer/peer_linux.rs`, `co_producer/secret.rs`
- Modify:
  - `crates/vizdaw-gpui/Cargo.toml`: the dependencies of the Tech Stack.
  - `crates/vizdaw-gpui/src/lib.rs`: `pub mod co_producer`; in `run`, before `launch`, `co_producer::live::install(cx)` (after `Prefs::open()`).
  - `crates/vizdaw-gpui/src/app_state.rs` (shared): `pub co_producer: Option<vizdaw_app::co_producer::CoProducer>` (None in tests until a test installs one).
  - `crates/vizdaw-mcp/src/lib.rs`: `support_dir_from_env` uses `$HOME/.local/share/vizdaw` off macOS (Ruling 3); its test gains the Linux branch.
  - `scripts/make-gpui-app.sh`: copy `vizdaw-mcp` into `Contents/MacOS`, beside `vizdaw-scan`; `.github/workflows/ci.yml:120`: add `-p vizdaw-mcp`.
- Test: `crates/vizdaw-gpui/tests/co_producer_seams.rs` (new)

**Interfaces:**
- Consumes: Tasks 1–4; `platform_macos::peer::audit_token`; `core_control::{Server, Config, Role}`; `plugin_manager::REVEAL`.
- Produces:
  - **`live.rs`** (ports `S/VizDAWApp.swift:63-130,466-490`): `pub fn install(cx: &mut App)` builds `CoProducer` with the support folder `settings::support_path(env)` else `vizdaw_ffi::recovery::support_dir()`; `LiveSink` (start: `make_private` of the socket's folder, then `control::co_producer::start(path, cx)`; stop; `mark_off`: writes the empty marker only where nothing is, never through a link, `:83-94`); `approval_store(env) -> Box<dyn ApprovalStore>`: `MemoryApprovalStore` with `VIZDAW_TEST_HOOKS=1`, else the platform's store; `client_facts() -> Box<dyn ClientFacts>`; the metrics `open` (`MetricsRecorder::open`) and `make_private`; `StandInFolders` with the open documents' project IDs; `server_path() -> PathBuf`: `vizdaw-mcp` beside `std::env::current_exe()` (`S/CoProducerSettingsView.swift:18-21`).
  - **`facts_macos.rs`** (ports `S/DarwinClientFacts.swift`): `DarwinClientFacts: ClientFacts` through `objc2-security` (`SecCodeCopyGuestWithAttributes` by audit token and by pid, `SecCodeCheckValidity`, `SecCodeCopySigningInformation`, `SecStaticCodeCreateWithPath`) and `libc` (`proc_pidinfo(PROC_PIDTBSDINFO)`, `proc_pidpath`, `sysctl(KERN_PROCARGS2)` then `parse_proc_args`). The bundle name reads the `.app`'s `Info.plist` with `platform_macos::plist`.
  - **`facts_linux.rs`** (Ruling 8): `LinuxClientFacts: ClientFacts`. `peer` and `process` read `/proc/<pid>/exe` (the path), `/proc/<pid>/stat` (`parse_proc_stat`) and `cmdline` + `environ` (`parse_nul_list`) for `launch`; `valid: false`, no team, no cdhash, so no caller is ever known. `bundled_mcp_hash` and `bundle_name` answer None.
  - **`peer_linux.rs`**: `pub fn peer_token(fd: RawFd) -> Option<[u32; 8]>` via `getsockopt(SOL_SOCKET, SO_PEERCRED)`: the uid at word 1, the gid at word 2 and the pid at word 5, as the audit token lays them out; the rest 0. `control::co_producer::start` passes `platform_macos::peer::audit_token` on macOS and this on Linux as `Config::peer`.
  - **`store_macos.rs`** (ports `S/KeychainApprovalStore.swift`): `KeychainApprovalStore: ApprovalStore`, one generic-password item, service "VizDAW Co-Producer approvals", account "approvals" (`:13-14`), the label the service; save updates, else adds; the error "The Co-Producer approvals could not be saved (<status>)." (`:50`).
  - **`secret.rs`** (built on both platforms; Ruling 5): the Secret Service protocol's pure parts: `ATTRIBUTES: [("application", "vizdaw"), ("item", "co-producer-approvals")]`, `LABEL = "VizDAW Co-Producer approvals"`, `CONTENT_TYPE = "application/json"`, and `save_error(why: &str) -> String` (Swift's sentence with the D-Bus error for the status).
  - **`store_linux.rs`**: `SecretServiceApprovalStore: ApprovalStore` over `zbus::blocking`: open a `plain` session on `org.freedesktop.secrets`, `SearchItems(ATTRIBUTES)`, unlock with `Unlock` (a prompt, if one comes, is followed), `GetSecret`, decode with `decode_all`. Save: `CreateItem` on the `default` alias with `replace: true`. Any D-Bus failure loads as none and saves as `Err(save_error(...))`.
- [ ] **Step 1: Write the failing tests** in `co_producer_seams.rs`:
  - `test_hooks_keep_approvals_in_memory` (Review Focus 3): `approval_store(env)` with `VIZDAW_TEST_HOOKS=1` is the memory store (a `kind()` answer of "memory"; add `fn kind(&self) -> &'static str` to `ApprovalStore` with a default "memory"), and without it the platform's ("keychain" on macOS, "secret-service" on Linux). The platform store is built but never loaded or saved.
  - `the_off_marker_is_never_a_link`: in a temp support folder, `mark_off(true)` writes an empty `co-producer.off`; with a symlink there already, it leaves the link and its target alone; `mark_off(false)` removes the marker.
  - `the_server_path_is_beside_the_app`: `server_path()` ends in `/vizdaw-mcp` and its parent is the test binary's folder.
  - `secret_attributes_are_vizdaws`: the attributes and label above; `save_error("org.freedesktop.DBus.Error.ServiceUnknown")` reads "The Co-Producer approvals could not be saved (org.freedesktop.DBus.Error.ServiceUnknown).".
  - Linux only (`#[cfg(target_os = "linux")]`): `peer_token_reads_this_process` (a `UnixStream::pair()`: word 5 is `std::process::id()`); `linux_facts_never_know_a_caller` (`LinuxClientFacts.process(own pid)` has our exe path and `valid == false`, and `ClientIdentity::decide` on our own token is `Unverified`); `a_missing_secret_service_is_no_approvals` (with `DBUS_SESSION_BUS_ADDRESS` pointed at a path in a temp folder where nothing listens, `load()` is empty and `save(&[])` is `Err` starting "The Co-Producer approvals could not be saved").
  - macOS only: `darwin_facts_read_this_process` (`DarwinClientFacts.process(own pid)` answers our pid, a parent above 0 and a non-empty `launch`).
  - `vizdaw-mcp`: `support_dir_follows_the_platform` (in `crates/vizdaw-mcp/src/lib.rs`'s tests), with `HOME=/h` and no `VIZDAW_SUPPORT_DIR`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test co_producer_seams` and `cargo test -p vizdaw-mcp`. Expected: FAIL.
- [ ] **Step 3: Implement.** Check the `objc2-security` feature names in `~/.cargo/registry/src/*/objc2-security-0.3.2/Cargo.toml` and the zbus features with `cargo tree -i zbus` (they must match the lock's 5.13.2 so nothing new is fetched). Every `unsafe` block has a `SAFETY:` comment, as `platform-macos/src/peer.rs` does.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-mcp`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the support folder, socket, peer, facts and approval stores`.

### Task 6: The Co-Producer socket and its calls

**Files:**
- Create: `crates/vizdaw-gpui/src/control/co_producer.rs`
- Modify:
  - `crates/vizdaw-gpui/src/control.rs` (shared), only these:
    - `pub mod co_producer;` beside `files` and `measure`;
    - `CallSource` gains `fn tag(&self) -> SourceTag { SourceTag::Developer }` (a default method) and `pub enum SourceTag { Developer, CoProducer }`;
    - `PendingWait` gains `tag: SourceTag`, set in `start_wait`; `check_waits` keeps (does not answer or drop) waits of another tag;
    - `PendingWait`, `start_wait`, `check_waits`, `facts`, `target` and `screenshot` become `pub(crate)`;
    - `app_wide`: before `APP_COMMANDS`, `co_producer::run_app_wide(id, args, cx)` (one arm);
    - `handle`: `settings.co_producer_answer` and `automation.write` go to `co_producer::developer(id, args, window, cx)` (one arm);
    - `not_yet`'s list gains the five ids.
  - `crates/vizdaw-gpui/src/control/files.rs`: `PendingJob` and `PendingCall` gain `tag: SourceTag`; `check_calls` and `check_jobs` keep entries of another tag; a job whose tag is `CoProducer` takes a new alert as its failure and calls `co_producer::job_ended` (`S/ControlChannel.swift:228-300`, `coProducer: true`).
- Test: `crates/vizdaw-gpui/tests/co_producer_channel.rs` (new)

**Interfaces:**
- Consumes: Tasks 1–5; `control::{handle, Handled, target, start_wait, check_waits, screenshot}`, `files::{defer, check}`, `vizdaw_ffi::control::{ControlResult, result_json, control_command_reads, control_host_busy}`, `vizdaw_ffi::co_producer::planned_row`.
- Produces (ports `M/CoProducerCommands.swift:34-227,286-453,524-601` and `S/ControlChannel.swift`'s Co-Producer parts):
  - `pub struct CoProducerCalls(pub Server)`: a `CallSource` whose `tag()` is `CoProducer` and whose `screenshot_path` is the server's.
  - `pub fn start(path: &Path, cx: &mut App) -> Option<String>` (`S/ControlChannel.swift:74-84`): a `Role::CoProducer` server with `app_timeout` 60 s and the platform peer hook; its own pump timer at `PUMP_INTERVAL` running `pump(&calls, cx)`; prints "vizdaw: Co-Producer on <path>" to stderr. A start error is `error_message` under the title "Co-Producer". `pub fn stop(cx)`: stops the server (queued calls answered `shutting_down`) and ends the timer.
  - `pub fn pump(calls: &impl CallSource, cx: &mut App) -> Tick`: never sets `ChannelOn` (`S/ControlChannel.swift:18-19`: with only Co-Producer on, the composer's sheets show). Up to `MAX_CALLS_PER_TICK` calls through `execute`; then `check_waits`, `files::check` and this module's pending answers; then `check_approvals` every tick and `tidy(all: false)` every 100 ticks (`:139-143`).
  - `fn execute(call: &Call, calls, cx)` (`:397-425`): a client that left is skipped; `control_host_busy()` is `busy` `HOST_BUSY`; `state.get` (not `input`), `wait` and `ui.screenshot` are read as the developer channel reads them (the `wait` tagged `CoProducer`); anything else goes to `run`.
  - `fn run(command, peer: Option<PeerRow>, cx) -> Handled` (`M/CoProducerCommands.swift:34-181`), arm by arm:
    - `command.run`: a read runs through `control::handle` with no enter; `refused_in_26` is `not_allowed` "Co-Producer cannot run <id>."; `changes_work` is `not_allowed` "<id> changes your work: preview it with co_producer.preview and apply it with the composer's yes." (`:56-58`); else enter (stamp now), `command`, leave.
    - `command(id, args, doc, cx) -> Handled` (`:220-227`): the alert id before, `control::handle(CommandRun)`, then `take_alert` (`:425-436`: a new alert is the failure, and is cleared, so no sheet opens) and `recorded` (`:293-309`: an outward path goes to `co_producer_file`, a job to `outward_jobs`).
    - `co_producer.begin`, `.end`, `.status`, `.preview`, `.notes`, `.note`, `.export_folder`, `.plugins`, `.params`, `.midi_notes`, `.automation`, `.metrics`, each answering its `ControlResult` through `result_json` (`:68-177`); `.export` (`:340-420`) and `.starter` (`:542-601`) answer later (below); `.apply` (`:101-105,677-703`) through Task 4's `approve`, then `apply` (`:186-216`: enter, take with the approval, every planned command with its "<id>: done", "<id>: <message>" or "<id>: <NOT_RUN>" line, leave) or a wait.
    - A `window` naming no document is `NO_WINDOW`; none open is `NO_DOCUMENT`.
  - **Pending answers** (this module's own list, by token): `Approval { doc }` (the call extended to `approval_wait() + 30 s`, `S/ControlChannel.swift:188-203`; answered with the wait's outcome, or `NOT_ALLOWED` when it expired), `Export { doc, job, folder, alert_before, deadline }` (`:387-420`) and `Starter { doc, row, deadline }` (`:584-601`). `caller_waiting` is `calls.is_waiting(token)`.
  - `pub fn job_ended(doc, job, cx)` (`:323-329`).
  - `pub fn tidy(all: bool, cx)` (`:441-453`); the switch going off calls `refuse_all` then `tidy(true)`.
  - `pub fn run_app_wide(id, args, cx) -> Option<Result<Value, ControlError>>`: Task 3's `run_app_wide` on `AppState.co_producer`, `stop` and `tidy(true)` when it turned off. `pub fn developer(id, args, window, cx) -> Handled`: `settings.co_producer_answer` (Task 4's `answer_hook`, then the stretch with `Sheet` for an allowed wait) and `automation.write` (`creative::run` on the target document).
  - The starter's new song is made through `crate::new_document`'s path without an alert (Swift `newProjectQuietly`) and closed with `store.close` (no question) when refused.
- [ ] **Step 1: Write the failing tests** in `co_producer_channel.rs`, on `FakeCalls` (copy `tests/control.rs:21-100`, with a `tag()` of `CoProducer`) and `demo_fake()`, with an installed `CoProducer` (memory store, `FakeSink`, fake clock). Port `T/CoProducerCommandsTests.swift` by name, each with its assertions, where its subject is here: `commands_run_between_enter_and_leave` (`:56-72`), `no_request_no_change` (`:74-86`), `apply_runs_the_plan_and_reports_every_command` (`:88-127`), `begin_end_and_preview_pass_through` (`:129-162`), `begin_passes_asked` (`:164-192`), `plugins_answer_the_list` (`:194-216`), `params_answer_for_the_document` (`:218-243`), `reads_enter_nothing` (`:245-264`), `no_sheets_for_mixer_edits` (`:266-284`), `mixer_edits_run_only_after_a_take` (`:286-339`), `notes_note_and_folder_pass_through` (`:365-419`), `turning_the_switch_off_ends_the_request` (`:421-433`), `no_document_is_no_document` (`:435-448`), `change_chores_are_refused_on_command_run` (`:450-471`), `change_chores_run_only_after_a_granted_take` (`:473-547`), `export_runs_the_planned_command` (`:549-583`), `export_of_a_dawproject_answers_its_report` (`:585-607`), `written_files_are_recorded` (`:609-690`), `a_refused_plan_runs_nothing` (`:692-711`), `a_refused_export_leaves_no_folder` (`:713-741`), `an_export_while_recording_plans_nothing` (`:743-753`), `no_sheets_for_chores` (`:755-777`), `requests_the_gate_refuses_are_not_allowed_here_too` (`:779-784`), `turning_off_stops_and_closes_requests` (`:786-798`), `idle_tidy_ends_only_idle_requests` (`:800-814`), `alerts_are_the_calls_failure` (`:816-833`), `starter_opens_one_new_song` (`:937-968`), `bad_starter_opens_no_window` (`:970-1008`), `a_failed_new_song_posts_no_alert` (`:1010-1026`), `a_refused_end_closes_the_new_song` (`:1028-1049`), `one_starter_at_a_time` (`:1051-1078`), `a_starter_that_never_shows_closes_its_song` (`:1080-1099`), `reads_answer_for_the_document` (`:1101-1147`), `no_sheets_for_creative_edits` (`:1196-1232`), `metrics_read_answers_totals` (`:1234-1278`), `metrics_read_needs_a_known_window` (`:1280-1290`). (`a_copy_path_is_known_by_its_place` and `open_routes_a_copy_to_open_copy`, `:882-935`, are S7's.)

  New:
  - `a_failed_command_still_leaves` (Review Focus 5): a scripted `track.rename` failure; `calls()` ends `…, co_producer_leave`.
  - `one_sheet_per_document` (Review Focus 2): a `needs_yes` apply on A waits (no reply yet); a second on A answers `busy` "VizDAW is already asking the composer about another change."; one on B waits too.
  - `a_preview_that_needs_no_yes_applies_with_no_sheet` (the owner's rule): with `set_pending(Ok(PreviewRow { needs_yes: false, .. }))` the apply runs at once, `calls()` has `co_producer_take(<token>,1 commands,None)`, and no model has `co_producer_approval`.
  - `the_sheet_answer_applies_once`: a waiting apply, then `settings.co_producer_answer {allow: true}` over a developer `FakeCalls` (test hooks on): the Co-Producer call is answered `{doc, results: ["track.rename: done"], undo}` and the hook `{app, kind: "unverified", …}`; a second hook is `failed` "No Co-Producer approval is waiting.".
  - `the_two_channels_keep_their_answers`: a developer `wait` and a Co-Producer `wait` pending at once are each answered on their own source; neither is dropped by the other's pump.
  - `automation_write_on_the_developer_channel`: `automation.write` with the core's arguments answers status "Write Automation" and `calls()` has `run_creative(automation.write)`.
  - `only_the_developer_channel_sets_channel_on`: after a Co-Producer `pump`, `control::channel_on(cx)` is false.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test co_producer_channel`. Expected: FAIL.
- [ ] **Step 3: Implement.** The enter, the command and the leave run in one `cx.update` stretch with no defer between them. `control::handle` already refuses dialogs under any channel (it answers `ControlError::dialog`), so no panel opens for a Co-Producer call.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the socket and its calls`.

### Task 7: Settings › Co-Producer and its two alerts

**Files:**
- Create: `crates/vizdaw-gpui/src/settings_window/co_producer.rs`
- Modify: `crates/vizdaw-gpui/src/settings_window/mod.rs`: `mod co_producer;`, `co_producer_tab` draws it (`:1151-1153`), `SettingsTab::height` gains `CO_PRODUCER_HEIGHT`, and the tab's show calls `read_co_producer` (as `read_eqs`).
- Test: `crates/vizdaw-gpui/tests/settings_co_producer.rs` (new); update `tests/settings_window.rs:160-165` (it asserts the placeholder).

**Interfaces:**
- Consumes: Tasks 1–3, 6; `super::{switch, caption, form_row, section, text}`, `super::keys::button`, `crate::alerts::ask`, `sheet_host::Ask`, `song_notes::open_command_for` (Show in Finder opens the folder with `open` or `xdg-open`), `plugin_manager::REVEAL`, `cx.write_to_clipboard`.
- Produces (ports `S/CoProducerSettingsView.swift`, 500 wide, `:64`):
  - The rows, in order:
    1. the switch "Co-Producer" (`:25-26`), through `run_app_wide("settings.co_producer")`;
    2. the caption (Ruling 6's rewording of `:28`);
    3. the status (`:32-34`);
    4. when on: the server's path, as text labelled "The Co-Producer server's path: <path>" (`:41`), and "Copy Path" (`:43`), labelled "Copy the Co-Producer server's path" (`:47`);
    5. the copies line (`:50-53`);
    6. the problem in `state_warning` (`:54-58`);
    7. the unsaved songs' line with "Show in Finder" (`REVEAL`'s word off macOS: "Show in Files"), labelled "Show the notes and copies of unsaved songs in Finder" (in Files off macOS), and "Delete…" labelled "Delete the notes and copies of unsaved songs" (`:93-112`);
    8. `section(APPROVALS_TITLE)`: the empty line, or each row with "Revoke" labelled "Revoke: <accessibility>", then "Revoke All" labelled "Revoke all approvals" (`:147-179`);
    9. `section("Time")` (`:138`): the switch `LABEL`, labelled "Count where my time goes" (`:118-119`); the caption; the overview line; "Delete All Time Records…" labelled "Delete all time records", disabled with no overview (`:128-130`); the problem.
  - The alerts, asked only by the composer's own click (`:79-80`), through `crate::alerts::ask` on the Settings window:
    - "Delete notes and copies?" with `confirm_message()`, "Delete" (destructive, labelled "Delete the notes and copies of songs never saved") and "Cancel" (`:71-78`);
    - "Delete all time records?" with "This deletes everything VizDAW has counted about where your time goes, for every song. It cannot be undone." (`:87`), "Delete" (destructive, labelled "Delete all time records") and "Cancel" (`:81-88`).
  - `pub const CO_PRODUCER_HEIGHT: f32` for the tab's rows.
- [ ] **Step 1: Write the failing tests** in `settings_co_producer.rs` (an installed `CoProducer`, `FakeSink`, memory store, fake recorder):
  - `the_tab_shows_the_switch_off_by_default` (README 334, 421): the switch is `off`; the status "Co-Producer is off: your assistant cannot reach VizDAW."; no path row; the overview "No time records."; "Delete All Time Records…" disabled.
  - `turning_it_on_shows_the_path` (README 334): a click on the switch starts the sink; the status is the on sentence; the path row and "Copy Path" show; "Copy Path" puts the path on the clipboard (`cx.read_from_clipboard()`).
  - `a_failed_start_says_why`: the sink answers "the folder /x belongs to another user"; the switch stays off and the problem reads "Co-Producer could not start: the folder /x belongs to another user".
  - `the_unsaved_songs_line_and_its_delete` (README 358a): two stand-ins of no open song: "Notes and copies kept for 2 unsaved songs (…)"; "Delete…" asks "Delete notes and copies?" with "Delete the notes and copies Co-Producer kept for 2 songs that were never saved?"; Cancel deletes nothing; Delete calls the fake `delete` with the open songs' IDs.
  - `the_approvals_list_and_revoke` (README 357, 364): two stored approvals list as Task 1's rows; Revoke on the first leaves one; Revoke All leaves the empty line.
  - `delete_all_time_records_asks_first` (README 430): with an overview, the button asks "Delete all time records?"; Cancel keeps it; Delete calls `clear_and_delete_all` (counting on) and the line reads "No time records.".
  - `delete_over_the_channel_asks_nothing` (Review Focus 4): `settings.delete_time_records` over a developer `FakeCalls` deletes with no alert up.
  - `the_tab_reads_once_per_show`: three `cx.refresh()` rounds after the tab shows add no `co_producer_copies_size` call and no `list` call.
  - `settings_window.rs`: the Co-Producer tab's body no longer says "Co-Producer comes in a later version."; it records the switch "Co-Producer".
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test settings_co_producer --test settings_window`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `plugins.rs` for the rows and the ask.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: Settings › Co-Producer and its alerts`.

### Task 8: The approval sheet

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/co_producer_approval.rs`, `crates/vizdaw-gpui/src/co_producer/press.rs`
- Modify: `crates/vizdaw-gpui/src/sheets/mod.rs` (the module); `crates/vizdaw-gpui/src/shell.rs` (shared): in the `AppState` observer, put the sheet up on the document's window when its model's `co_producer_approval` appears, and take it down when it goes.
- Test: `crates/vizdaw-gpui/tests/co_producer_sheet.rs` (new)

**Interfaces:**
- Consumes: Task 4 (`ApprovalSheetModel`, `is_real_press`, `respond`), Task 6 (running the stretch for `Respond::Apply`), `sheet_host::{Sheet, SheetButton, ButtonRole}`.
- Produces (ports `S/CoProducerApprovalSheet.swift`):
  - The card, 520 wide (`:40`): the title; then, at `Ask`, the message, the item lines in a list 60 to 260 high labelled "The changes: <lines joined by "; ">" (`:68-80`), the checkbox "Always allow <App>" with its line, or the unknown line (`:81-97`), and "Don't Allow" (`DefaultCancel`: Return and Esc) and "Allow" (`:98-113`); at `Warning`, the warning in `state_warning`, "Cancel" (`DefaultCancel`) and "Always Allow Anyway" (`:117-141`); the refused line under both (`:31-37`).
  - `pub trait PressSource { fn press(&self, window: &Window, cx: &App) -> PressFacts; }` as a `Global` (`PressGlobal`), with `LivePress` and, for tests, `FakePress`. `LivePress` (Ruling 10):
    - macOS: `NSApp.currentEvent` read through `objc2-app-kit` during the click: its type, key code, whether its window is this GPUI window's `NSWindow`, `CGEventGetIntegerValueField(…, kCGEventSourceUnixProcessID)` (field 41) and its age from `NSProcessInfo.systemUptime`;
    - Linux: `LeftMouseUp` in the sheet's window from this process, age 0: GPUI's X11 events do not say who sent them (a Linux gap);
    - both: a press during `control::is_channel_click()` is `kind: None`.
  - Allow and Always Allow Anyway call `model.allow(real)`/`allow_anyway(real)` with `is_real_press(press)`; a refused press shows `REFUSED_LINE` and prints "refused <button> press: type <t> key <k> in sheet window <b> source pid <p> own pid <o> age <a> s" to stderr (`:52-56`; the Swift log's fields).
  - Asking requests the composer's attention once, without activating VizDAW: `NSApp.requestUserAttention(NSInformationalRequest)` on macOS; nothing on Linux (`:185-189`). Under the developer channel nothing shows or asks (`sheet_host`'s rule).
- [ ] **Step 1: Write the failing tests** in `co_producer_sheet.rs` (`FakePress`, two windows on two fakes, an installed `CoProducer`; the sheet shows because no developer channel is on):
  - `the_sheet_says_who_asks_on_screen` (README 356): an unverified caller's apply shows "Allow Co-Producer to Change Your Song?", the message with "(it calls itself "e2e")", the item "Track Audio 1: name Audio 1 → Kick", and the checkbox "Always allow e2e".
  - `return_and_esc_never_allow` (README 361): each answers Don't Allow; the Co-Producer call is answered `NOT_ALLOWED`; `calls()` has `co_producer_forget(<token>)` and no `co_producer_take`.
  - `allow_with_a_real_press_applies` (README 356): `FakePress` answers a fresh left-mouse-up from pid 0 in the window; Allow runs the stretch with `Sheet`; the sheet goes.
  - `a_refused_press_keeps_the_sheet` (README 362): `kind: None`; the refused line shows and nothing applies.
  - `a_channel_click_never_allows` (Review Focus 1): `ui.click` on "Allow" through a developer `FakeCalls` finds no sheet (the channel hides it); with the channel off, a press inside `is_channel_click` is refused by `LivePress`.
  - `always_allow_for_an_unverified_caller_warns_first` (README 358): the box ticked, Allow shows the warning; Cancel returns with the box unticked and nothing saved; Always Allow Anyway saves an `unverified:` approval and applies.
  - `a_stale_sheet_is_a_no` (README 366): a hand edit (the fake's version moves) closes the sheet at the next pump with `NOT_ALLOWED`; so do the fake clock past `approval_wait()`, the document closing and the switch going off.
  - `the_sheet_shows_on_its_own_document` (Review Focus 2): B key, an apply for A: the sheet is on A's window; Allow applies on A's fake only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test co_producer_sheet`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `sheets/relink.rs` for a sheet the model puts up. Don't Allow is the default, so Return never allows.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the approval sheet`.

### Task 9: The time probe

**Files:**
- Create: `crates/vizdaw-gpui/src/co_producer/probe.rs`, `crates/vizdaw-gpui/src/co_producer/menu_probe_macos.rs`
- Modify:
  - `crates/vizdaw-gpui/src/co_producer/live.rs`: `probe::follow(cx)` after `install`;
  - `crates/vizdaw-gpui/src/menu_bar.rs` (the Linux in-window bar): `probe::menu_began`, `probe::menu_chose(title)` and `probe::menu_ended` where its menu opens, an item is chosen and it closes (three calls);
  - every window root's render (each view a `cx.open_window` call creates: the document, Mixer, editor, Media Pool, Modify panel, Settings, Plugin Manager and plug-in windows; find them with `grep -rn open_window crates/vizdaw-gpui/src`): `.capture_any_mouse_down(probe::note_input)` and `.on_scroll_wheel` capture through one helper `probe::watch_input(div)`.
- Test: `crates/vizdaw-gpui/tests/co_producer_probe.rs` (new)

**Interfaces:**
- Consumes: Task 2 (`CoProducerMetrics`, `MetricsTicker`, `MetricsContext`, `classify`, `StepEvent`, `take_steps`, `watch_steps`); `AppState::{windows, key window}`; `cx.observe_keystrokes`.
- Produces (ports `S/MetricsProbe.swift`):
  - `pub fn follow(cx)`: starts the probe while `metrics.on()` and stops it when off, on each change (an `AppState` observer).
  - `start`: a `MetricsTicker` at `timing(env).1`; one `tick` at once, then a timer at the sample interval; `observe_keystrokes` and the roots' mouse and scroll captures note only the time of input (`:55-63`); the step sink (`watch_steps` on every document); on macOS `menu_probe_macos::observe` (NSMenu `didBeginTracking`, `willSendAction` with the item's title, `didEndTracking` for the main menu, through `NSNotificationCenter` and `block2`, `:64-102`; the session closes on the next turn, `cx.defer`).
  - `stop`: the timer, the observers and the step sink go; `watch_steps` off everywhere (`:107-118`).
  - `tick` (`:135-157`): when due, the `MetricsContext` of the key window (or the last key window when VizDAW is in the background), with `MetricsWindow` from the window's kind, the recording document first, else the window's, else the front one; `sample(clock, classify(ctx), song)`; the song row is the project ID and the title, never a path (`:160-162`).
  - Each tick also drains `take_steps()` of every document into `note_step` and `note_undo` (redos are not counted, `:165-172`).
- [ ] **Step 1: Write the failing tests** in `co_producer_probe.rs` (a `FakeRecorder`, fast timing, the fake clock):
  - `the_probe_samples_the_key_window` (README 422): counting on, a document window key, input noted: one tick samples `Editing`; with the pencil and the piano roll, `Composing`; with the Mixer window key, `Mixing`.
  - `idle_is_not_counted` (README 424): no input for 91 s on the fake clock and nothing playing: the sample's category is None.
  - `steps_and_undos_reach_the_recorder` (README 425): two track renames and one Undo: the recorder has two `note_step` with their labels and one `note_undo`.
  - `the_probe_stops_with_the_switch` (Review Focus 4, README 431): counting off: the timer is gone, a tick samples nothing, `watch_steps` is off on every document, and no `Metrics` folder exists in the temp support folder.
  - `a_linux_menu_session_is_timed`: through `probe::menu_began`, `menu_chose("Mixer")` and `menu_ended` 12 s apart on the fake clock, the recorder has one `note_menu(12000, Some("Mixer"))`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test co_producer_probe`. Expected: FAIL.
- [ ] **Step 3: Implement.** The macOS menu observers are added at `start` and removed at `stop`; GPUI tests run without them (the test platform has no `NSApp`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the time probe`.

### Task 10: The Co-Producer badge

**Files:**
- Create: `crates/vizdaw-gpui/src/co_producer_badge.rs`
- Modify: `crates/vizdaw-gpui/src/lib.rs` (the module); `crates/vizdaw-gpui/src/track_headers.rs` (the name cell, `:851-873`); `crates/vizdaw-gpui/src/mixer_view.rs` (the strip's name, `:2440-2460`)
- Test: `crates/vizdaw-gpui/tests/co_producer_badge.rs` (new)

**Interfaces:**
- Consumes: `strip_palette::tokens` (`t.accent`), `RegistryScope`.
- Produces:
  - `pub const SIDE: f32 = 12.` (`M/AppIcon.swift:66`), `pub const LABEL: &str = "Added by Co-Producer"` (`:64`).
  - `pub fn badge(scope: &mut RegistryScope) -> AnyElement` (Ruling 7): a 12×12 box holding three circles of the owner's glyph (`symbiotic-design/icons/svg/glyph-10.svg`), scaled from its 24-unit view box by 0.5 (the numbers were taken out in slice 10s: they are the glyph itself, which is all rights reserved). Each circle is an absolutely placed `div` with `rounded_full`, no fill and a 1 px border in `t.accent`. It records `scope.control("image", LABEL, true)`.
  - The track header's name cell ends with the badge when `lane.co_producer`; the name's room shrinks by `SIDE` and 4 px (`E/LaneHeaderView.swift:200-207`). The strip's name row shows it after the name, 2 px apart (`S/ChannelStrip.swift:367-371`). Sends and slots show none (8b Ruling 3).
- [ ] **Step 1: Write the failing tests** in `co_producer_badge.rs`:
  - `a_co_producer_track_shows_the_badge` (README 348): with `set_co_producer(3, 30, true)`, the header records the image "Added by Co-Producer" inside track 30's row; track 31's has none.
  - `a_co_producer_strip_shows_the_badge` (README 348): with `set_strip_co_producer(2, true)`, the strip's name records it; another strip's does not.
  - `make_mine_takes_the_badge_away` (README 350): after `track.make_mine` on track 30 (the fake clears the mark), the image is gone.
  - `the_badge_draws_in_every_theme`: for each of the six themes the image is recorded and the render does not panic.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test co_producer_badge`. Expected: FAIL.
- [ ] **Step 3: Implement.**
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `co-producer: the badge on headers and strips`.

### Task 11: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (shared). Append at the end of the file: a copy of `McpProc` and its helpers from `e2e.rs:5086-5293` (`mcp_text`, `wait_for_path`, `NO_SHEET`, `try_answer`, `answer_sheet_with`, `answer_sheet`, `assert_no_sheet`) and `lane_marked` (`:5496-5510`), then the three tests. Reuse `App::start_with` 63, `temp_home` 134, `wait_for_state` 190, `window_numbers` 227 and `wait_for_undo` 919.
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–10.
- [ ] **Step 1: Write the three tests.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home and `VIZDAW_TEST_HOOKS=1`, `VIZDAW_TRASH_DIR` in it.
  - `McpProc::start` finds `vizdaw-mcp` beside the app's binary: `Contents/MacOS/vizdaw-mcp` in a `.app`, else the binary's own folder (`target/debug/vizdaw-mcp`). It sets `HOME` and `VIZDAW_SUPPORT_DIR=<home>/support`, as Swift's did.
  - **`gpui_co_producer_over_mcp`**: Swift's `co_producer_over_mcp` (`e2e.rs:5295-5510`), every step and assertion: off by default; the socket at 0600 in a 0700 folder; two tracks as one undo step "Co-Producer: Add Two Tracks" and one copy; the marks and names; the rename's token, a bad token with no sheet, the sheet answered through the hook, the used token; the socket's own gate; Undo from VizDAW; and off again.
  - **`gpui_co_producer_approval_over_mcp`**: Swift's `co_producer_approval_over_mcp` (`e2e.rs:5717-5932`), with `VIZDAW_APPROVAL_WAIT_MS=2000`. Its raw clients are the unsigned test binary, so `kind` is "unverified" on both platforms, as Swift asserts (`:5809,5858,5877`; on Linux by Ruling 8).
  - **`gpui_co_producer_time_over_mcp`**: Swift's `co_producer_time_over_mcp` (`e2e.rs:7198-7367`), with `VIZDAW_METRICS_FAST=1`. The file-mode checks run on both platforms.
- [ ] **Step 2: Run** each on the Mac (the Global Constraints' e2e command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: Co-Producer over MCP, its approval and time counting`.

### Task 12: The checklist, manual checks and backlog

**Files:**
- Modify: `docs/superpowers/specs/2026-11-22-parity-checklist.md`, `docs/testing/manual-checks.md`, `docs/feature-backlog.md`, and this plan's Outcome.

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells, and the Linux gap's Status, are the controller's post-CI tick):
  - `automation.write` (:236): "S10l (`automation_write_on_the_developer_channel`; on the Co-Producer socket only through `co_producer.apply`)".
  - `settings.co_producer`, `settings.co_producer_answer`, `settings.co_producer_metrics`, `settings.delete_time_records` (:359-362): each "S10l (<its app or GPUI test>, `gpui_co_producer_over_mcp` / `gpui_co_producer_approval_over_mcp` / `gpui_co_producer_time_over_mcp`)", naming the e2e that uses it.
  - "Settings: Co-Producer" (:403): "S10l (`settings_co_producer`; on screen: M37)".
  - "Co-Producer approval (`CoProducerApprovalSheet`)" (:426): "S10l (`co_producer_sheet`; never under the channel: `settings.co_producer_answer`; on screen: M37)".
  - "Delete notes and copies?" and "Delete all time records?" (:448-449): "S10l (`settings_co_producer`; the channel's delete asks nothing; on screen: M37)".
  - The manual-checks heading "Co-Producer, time coaching and close prompts (README 395-438)" (:491): "S10l (395–432 by hand: M37; 433–438: S2's close and quit questions)".
  - e2e (:577, :579, :584): "S10l (`gpui_co_producer_over_mcp`)", "S10l (`gpui_co_producer_approval_over_mcp`)", "S10l (`gpui_co_producer_time_over_mcp`)".
- [ ] **Step 2: Manual checks** M37 and L43 (10k takes M36 and L42; none of M37–M39 or L43–L45 exists).
  - **M37 (Mac)**, README 334–344, 356–367 and 395–432, in the GPUI app built with `scripts/make-gpui-app.sh` (it now bundles `vizdaw-mcp`): Settings › Co-Producer on and off, Copy Path, and the MCP host steps with the copied path; the approval sheet with a real click, Tab and Space, Return and Esc, an accessibility press, a posted click, a signed host and the Keychain after a rebuild (Swift's 359–365, with the log line now on stderr); the unsaved songs' Show in Finder and Delete…; README 395–420 through the host; time counting 421–432 (including a menu left open for ten seconds in the menu bar); the badge in each of the six themes (README 348, 350); each alert's Cancel and Delete.
  - **L43 (Linux, XWayland):** Settings › Co-Producer draws with the system font and "Show in Files"; `vizdaw-mcp` reaches the app at `~/.local/share/vizdaw/co-producer.sock`; the approval sheet shows on the song's window, Return and Esc are Don't Allow, a click Allows; Always allow shows the warning first (every Linux caller is unverified) and the approval survives a relaunch in the desktop's Secret Service (note the keyring prompt, if any); with no Secret Service running, VizDAW asks every time and nothing breaks; time counting in the in-window menu bar; the badge.
- [ ] **Step 3: Backlog:**
  - Strike "The Co-Producer badge on GPUI headers and strips": `| ~~The Co-Producer badge on GPUI headers and strips~~ | **Done (<date>).** Done in slice 10l: the owner's glyph (three overlapping circles) drawn in the accent colour at the end of the header's name row and beside the strip's name, labelled "Added by Co-Producer". Slice 10h Ruling 9: …(the old text)… |`.
  - New rows: "The remaining Co-Producer MCP e2e in GPUI" (Ruling 1's six); "Co-Producer's real-press check on Linux" (Ruling 10: GPUI's X11 events do not name their sender, so a posted click is not refused; and no attention request on Linux); "Known callers on Linux" (Ruling 8: every Linux caller is unverified); "vizdaw-mcp's texts say Mac on Linux"; "The Co-Producer socket's `wait` across the two channels" only if Task 6's review found a gap.
  - Add a "GPUI slice 10l: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10j's.
- [ ] **Step 5: Commit** `docs: slice 10l checklist, manual checks and backlog`.

## Rulings made while planning

1. **The slice is all of Swift's Co-Producer app layer, the Settings tab, the sheet, the stores, time counting, the badge and three of the nine MCP e2e.** The README section cannot pass by hand without the socket, so the socket is in. The other six MCP e2e exercise the core's chores, mixer, creative and librarian calls, which run through the same generic `command.run` and `co_producer.*` paths as the three ported here; they wait for a later slice. Cost if wrong: a routing bug that only those flows hit is found by hand (M37) rather than by CI.
2. **The app layer decides; the GPUI layer acts.** Swift's `CoProducerCommands` ran commands through `ControlCommands.run`. In GPUI that path lives in `vizdaw-gpui/src/control.rs`, so `vizdaw-app` answers decisions (`Approve`, `Respond`, the rules) and `control/co_producer.rs` runs them. Cost if wrong: none; the tests follow Swift's by name across the two crates.
3. **The support folder.** Co-Producer's folder (socket, off marker, screenshots, `Metrics`) is `VIZDAW_SUPPORT_DIR` when set and absolute, else `~/Library/Application Support/VizDAW` on macOS and `~/.local/share/vizdaw` elsewhere, the very path `vizdaw-mcp` derives (Swift's `coProducerSupportDir`, `S/VizDAWApp.swift:484-490`). `vizdaw-mcp` learns the Linux default. The core's own support folder is not moved, so the existing e2e helpers (`support_in`, `surfaces_file`) keep their paths. Cost if wrong: under `vizctl`, the stand-ins (core folder) and the socket (Co-Producer folder) sit in two folders of the temp home; outside tests they are one.
4. **One pump machinery, two sources, kept apart by a tag.** The Co-Producer server gets its own pump timer and reuses the developer channel's waits, jobs and background calls. Each pending entry remembers its source's tag, and each pump answers only its own. The Co-Producer pump never sets `ChannelOn`, so with only Co-Producer on the composer's own sheets show (`S/ControlChannel.swift:18-19`). Cost if wrong: a missed tag check answers one source's call on the other's socket (`the_two_channels_keep_their_answers` pins it).
5. **The stores use crates already in the tree.** macOS: `objc2-security` (the objc2 0.3.2 family the app already uses) for the Keychain item, as Swift's `SecItem` calls. Linux: the Secret Service D-Bus API through `zbus` 5 (already built for the portal file panels), with a `plain` session (the secret crosses the session bus unencrypted, as with any local Secret Service client that does not negotiate DH). Cost if wrong: on Linux a process on the same session bus could read the approvals JSON while it is sent; the approvals only name apps, never song data.
6. **Copy that named the AI service, and platform words.** Swift's on and off sentences, the Settings caption and the time caption named the service (`M/CoProducerSettings.swift:30-31`, `S/CoProducerSettingsView.swift:28`, `M/CoProducerMetrics.swift:69-70`). They read, with "your assistant" in its place:
   - "Co-Producer is on: your assistant can reach VizDAW through vizdaw-mcp."
   - "Co-Producer is off: your assistant cannot reach VizDAW."
   - "Lets your assistant work on your songs through VizDAW's Co-Producer connection. Each request is one undo step, a copy of the song is saved first, and nothing that changes or deletes your own work happens without your yes."
   - the time caption with "Your assistant sees it only when you ask through Co-Producer, and never brings it up by itself." and, off macOS, "on this computer only" for "on this Mac only".

   Off macOS the warning reads "VizDAW can't check which program this is. Any program you run from a terminal could use this approval." and "Show in Finder" is "Show in Files". Cost if wrong: four sentences to reword.
7. **The badge is drawn, not embedded.** The crate draws every icon in code (`controls/knob.rs`'s `circle` quads, `PathBuilder` strokes) and has no asset source or SVG renderer. The glyph is three stroked circles, so three bordered, fully rounded `div`s at the view box's centres reproduce it exactly at 12 px, with no file copied from the design repo. The stroke is 1 px (the SVG's 1.2 of 24 scales to 0.6 px, below one device pixel at 1×). Cost if wrong: a slightly heavier stroke than the SVG at 2×.
8. **On Linux every caller is unverified.** Linux has no code signature to check, so `LinuxClientFacts` never answers `valid`, and `decide` gives `Unverified` keyed by the host's `/proc/<pid>/exe` path and label, or `Unknown`. The peer's pid comes from `SO_PEERCRED`, laid out at the audit token's word 5. Always allow on Linux always shows the warning first. Cost if wrong: Linux users confirm one extra warning per app.
9. **"<n> unsaved songs (<size>)" uses a port of Foundation's file byte count** (decimal units: "9 bytes", "12 KB", "1.5 MB", "1.23 GB", "Zero KB"). Swift's test compared against the formatter itself. Cost if wrong: a size reads "2.0 MB" where macOS would say "2 MB".
10. **The real-press check.** On macOS the sheet reads `NSApp.currentEvent` in the click handler, as Swift did, so a posted or accessibility press is refused. GPUI has no accessibility tree at the pin, so an accessibility press cannot reach the button at all. On Linux GPUI's X11 events do not name their sender: a click in the sheet's window counts, and only the control channel's own clicks are refused. Swift's `os.Logger` line goes to stderr with the same fields. Cost if wrong: on Linux, a program that can post X11 events can press Allow (a Linux gap row).
11. **Settings keys.** The switches are the GPUI preferences "coProducer" and "coProducerMetrics" (Swift's "VizDAW.coProducer" and "VizDAW.coProducerMetrics", without the prefix, as 9a dropped it for "list"). A value that is not a bool reads as off.
12. **Task 9's input capture is per window root**, through one helper, because GPUI has no app-wide event monitor; keystrokes come from `observe_keystrokes`. Cost if wrong: a window root that forgets the helper counts its mouse input as idle.

## Controller decisions

- Ruling 6: "your assistant" in the four sentences, and the Linux wording. Confirm, or give the owner's words.
- Ruling 1: three of the nine MCP e2e in this slice; the other six in a later one. Confirm.
- Ruling 8 and 10: on Linux every caller is unverified, and the press check cannot refuse a posted click. Confirm both as Linux gaps for 27.1.0.
- Ruling 5: the plain Secret Service session. Confirm.

## Outcome (2026-12-02)

Twelve tasks and a docs commit, in the commits c0d040b2..f14408f6 (16 commits), each task reviewed, then one final whole-branch review and one fix wave.

1. Final review M1: quit never wrote the pending time records, because `CoProducerMetrics::quit` had no caller and no task named it. Fixed in the fix wave: `control::co_producer::quit` now calls `probe::quit` after the server stops, in Swift's order (`applicationWillTerminate`): the documents' waiting steps go to the recorder, the probe stops, then the recorder closes and writes what is pending. Pinned by `quit_passes_on_the_waiting_steps_and_closes_the_recorder`. Cost if wrong: up to a minute of the composer's time records lost per quit.
2. The final review closed four earlier minors as fixed in code (Task 4's minors 1 and 2, Task 6's expiry gap, the stuck starter slot) and the `steps_seen` item as covered by the probe's stop; all five left the backlog row.
3. The `check_calls` comment in `files.rs` was wrong about calls not taken yet (they are dropped, as before the slice); the comment is fixed.
4. New backlog items from the final review: Delete All Time Records while counting is on counts a few seconds of buffered steps into the fresh records; `store_linux.rs:157` treats a dismissed unlock prompt as success. Both are in "GPUI slice 10l: review leftovers".
5. The Linux cells of the checklist stay for the controller's post-CI tick; the rulings in the list above stand as accepted by the final review.
