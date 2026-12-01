# 27.1.0 Slice 10j: Media Pool and Song Notes Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The GPUI app has the Swift app's Media Pool (window and right-pane view), its Rename Media sheet, Delete question and Compact's "Remove Old Co-Producer Copies?" offer, and Window › Song Notes. `window.media_pool`, `window.song_notes`, `media.compact` and `media.rename` answer on the control channel as Swift's did. The relink-and-trash e2e and the import e2e run whole.
- Window › Media Pool opens one window per document, titled "Media Pool — <title>". It lists Name, Duration, Channels, Origin, Uses, Used and Offline. Its buttons are Select Regions, Select Unused, Compact, Rename…, Relink…, Reveal in Finder (Show in Files off macOS), Import… and Delete. A row's right-click menu holds Select Regions, Rename…, Relink…, Reveal, a separator and Delete. A double-click on a row is Select Regions.
- The right pane's Media Pool view is the compact pool: Name, Duration and Offline, with one "Actions" menu (`S/MediaPoolWindow.swift:39-41,121-127,151-166`).
- Rename… asks in a sheet titled "Rename Media". Delete on an item that regions use first asks, listing them. Compact from the pool offers to remove old Co-Producer copies when the song has any.
- Window › Song Notes makes the song's `Notes.md` if needed and opens it in the system's editor. What fails is the window's alert "Song Notes".

**Architecture:**
- **Swift's model is ported as it was**, split by responsibility:
  - `M/MediaModel.swift:5-16,79-237` (the pool's rows and actions, not the relink part 10a–S7 already ported) → `vizdaw-app/src/media_pool.rs`
  - `M/CopiesOffer.swift` → `media_pool.rs` (`CopiesOffer`)
  - `M/SongNotes.swift` → `vizdaw-app/src/song_notes.rs`
  - `M/ControlCommands.swift:492-493,504-516,614-615` → the channel arms in those two modules
  - `S/MediaPoolWindow.swift` → `vizdaw-gpui/src/media_pool/{mod,window,pane}.rs`
  - `S/CopiesOfferSheet.swift` → `vizdaw-gpui/src/sheets/copies_offer.rs`; the Rename Media `TextPanel` (`S/MediaPoolWindow.swift:177-184`) → `sheets/rename_media.rs`
- **App (`vizdaw-app`).**
  - `media_pool.rs` (new): `MEDIA_POOL_COMMANDS`, the pool rows, the actions (each one undo step, through `DocumentModel`), `CopiesOffer`, and the channel arms.
  - `song_notes.rs` (new): `NotesOpener`, `open`, the menu entry and the channel arm.
  - `commands.rs`: `Ran` gains `open_media_pool: bool` and `open_notes: Option<String>`. `enabled`, `perform_from_menu_in`, `is_on` and `run_in` route `MEDIA_POOL_COMMANDS` to `media_pool`, beside the `TAKE_COMMANDS` arms.
- **Session seams.** `DocSession` gains `rename_media`, `remove_media`, `compact_media`, `media_users`, `media_file`, `notes_path`, `co_producer_copies` and `remove_co_producer_copies`. Each forwards to a core-ffi method that exists already (`core-ffi/src/session.rs:12658,12674,12724,12729,12740,5329,5579,5605`). `FakeSession` scripts them all.
- **GPUI.**
  - `media_pool/mod.rs` (new): the table drawn from rows held in the view's state, the selection rules and the action dispatch that the window and the pane share.
  - `media_pool/window.rs` (new): `MediaPoolWindow`, its own view and window kind, built as `modify_panel/mod.rs` is. It owns a `SheetHost`, drawn through `sheet_host`'s crate helpers (`put_up`, `press`, `key`, `render_card`).
  - `media_pool/pane.rs` (new): `MediaPoolPane`, an entity the document window holds and the right pane draws.
  - `sheets/rename_media.rs` and `sheets/copies_offer.rs` (new), on the `Sheet` trait, so either host shows them.
  - `song_notes.rs` (new): the opener global and the launch off the UI thread.
  - `app_state.rs`: `WindowKind::MediaPool`. `menus.rs`: Window › Media Pool and Song Notes. `control.rs` and `shell.rs`: open what `Ran` asks for. `panes.rs`: the Media Pool arm.
- **The core is not changed.** Every call exists (above). So do the registry entries (`core-control/src/registry.rs:2733-2744,2761-2763`), `state.get media` (`vizdaw-gpui/src/control.rs:1146-1160`), the relink jobs, the trash folder (`VIZDAW_TRASH_DIR`, `core-ffi/src/retention.rs:215-256`) and `DocumentModel::{media_rows, media_version, relink, import_audio_at}` (`vizdaw-app/src/jobs.rs:612,671,700`, `relink.rs:91`).

**Tech Stack:** Rust 2024; GPUI at the slice 1 pin (`App::open_with_system` is not used: it reports no failure); `core-ffi` (the eight calls above), `core-model` (`lane::valid_name`), `core-media` (the e2e's CAF writer), `core-control`, `vizctl`. No new dependency.

**Spec:** `docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md`.
- Earlier plans whose rulings hold:
  - plan 5b (`docs/superpowers/plans/2026-10-19-regions-in-editors.md`): Ruling 11 (retention: files go to the Trash on save), Ruling 13 (pool operations: used %, Delete removes the item and its regions in one step "Remove Media", the UI asks first; Select Regions shows the first sequence) and Ruling 15 (the channel names; `state.get windows` reports `media_pool`);
  - plan 8b (`docs/superpowers/plans/2026-11-16-co-producer-8b.md`): Ruling 4 (the notes file), Ruling 8 (Compact's offer: only from the pool's Compact buttons, never from a channel call; none ticked; Keep All default and Esc) and Ruling 9's `window.song_notes` (over a channel it only answers the path);
  - slice 10g Ruling 10 (the rest of `regions_normalize_relink_and_trash` belongs here).
- Parity rows in `docs/superpowers/specs/2026-11-22-parity-checklist.md`:
  - commands `window.media_pool`, `window.song_notes` (:204-205), `media.compact`, `media.rename` (:315-316);
  - windows "Media Pool" and "Song Notes" (:391, :393);
  - sheets "Remove Old Co-Producer Copies?" (:436) and `RelinkSheet` (:417; built in S7, its pool entry here);
  - e2e `audio_import_plays_and_reports_media` (:547) and `regions_normalize_relink_and_trash` (:548);
  - README headings, in part (Task 7 says which part): "Audio playback (plan 5a)" (:509), "Regions in the editors (plan 5b)" (:510), "Window, main views and panes (plan 7a)" (:520).
- Swift sources, all at tag `swift-parity-baseline`. Read them with `git show "swift-parity-baseline:<path>"`, quoted (zsh reads `:a` as a history modifier).
  - `S/` = `app/Sources/VizDAW/`, `M/` = `app/Sources/VizDAWAppModel/`, `T/` = `app/Tests/VizDAWAppModelTests/`.
  - The files:
    - `S/MediaPoolWindow.swift` (all of it): the window `:9-36`, the view `:41-97`, the report `:100-118`, the tables `:120-149`, the Actions menu `:152-166`, the row menu `:168-175`, rename, relink, reveal and delete `:177-201`
    - `M/MediaModel.swift`: `MediaPoolRow` `:6-16`, `poolRow`, `duration`, `originText` `:79-105`, `act` `:122-137`, `rename` `:141-145`, `compact` and `compactFromMenu` `:149-165`, `removeChosenCopies` `:169-173`, `remove`, `users`, `deleteQuestion` `:177-201`, `selectUsers`, `selectUnused` `:205-221`, `importIntoPool`, `file` `:234-237`
    - `M/CopiesOffer.swift` (all of it) and `S/CopiesOfferSheet.swift` (all of it)
    - `M/SongNotes.swift` (all of it)
    - `M/ControlCommands.swift:311` (the ids), `:492-493` (`window.media_pool`), `:504-516` (`media.compact`, `media.rename`), `:614-615` (`window.song_notes`); `M/CoProducerCommands.swift:511-514` (`failure`)
    - `S/AppCommands.swift:157-174` (the Window menu)
    - `M/WindowLayout.swift:31,43,190` (the pane view `media_pool`, "Media Pool", the right pane's views)
  - The tests:
    - `T/MediaModelTests.swift`: `poolRowsSayWhatTheWindowShows` `:41-52`, `renameTrimsAndSkipsBlankOrUnchangedNames` `:54-66`, `deleteAsksFirstWhenRegionsUseTheItem` `:68-85`, `selectingUsersShowsTheirSequence` `:87-101`, `selectUnusedPicksItemsWithoutRegions` `:103-109`, `rowsFollowTheMediaVersion` `:13-26` and `aFailedReadIsNotCached` `:28-39` (check them against `jobs.rs:612`; port only what `tests/relink.rs` lacks)
    - `T/CopiesOfferTests.swift` (all of it)
    - `T/SongNotesTests.swift` (all of it)
  - The Swift e2e is `crates/vizctl/tests/e2e.rs`: `audio_import_plays_and_reports_media` (:614-778) and `regions_normalize_relink_and_trash` (:812-984).
  - The README's manual steps are `app/README.md` at the tag: 109–117 (:985-1043), 123–125 and 127–128 (:1078-1120), 204 (:1961-1967), 345 (:2845-2847) and 354–355 (:2877-2881).
  - Every string below is copied from those files; cite the file:line next to each constant.

## Global Constraints

- **Rules from slices 7a–10h that still apply:**
  - The Swift app is retired: match its behaviour, but don't keep compatibility with it.
  - Use Swift's exact strings, citing file:line. This includes U+2014 in "Media Pool — <title>" (`S/MediaPoolWindow.swift:29`), the curly quotes U+201C and U+201D in "A new name for “<name>”:" (`:180`) and "“<name>” is used by …" (`M/MediaModel.swift:199`), U+203A in "Song › Audio 1, bar 1" (`:195`), and U+2026 in "Rename…", "Relink…" and "Import…".
  - The UI says "track", never "lane". The delete question's "<sequence> › <track>" uses the track's name.
  - No vendor or DAW brand names in repo text (Opcode, Logic, Apple beyond platform facts, Midas, Soundcraft, NI/Native Instruments, Microsoft, Ableton, Steinberg/Cubase, ROLI). Licence notices are exempt. "Reveal in Finder" is a macOS platform fact; off macOS the label is `plugin_manager::REVEAL`'s "Show in Files" (Ruling 13).
  - GPUI tests press `secondary-` keys.
  - Linux CI runs the GPUI tests and the e2e on the offline backend, and every 10j test must pass there. **Linux imports only VizDAW CAF files at the project rate until host track H4** (`core-media/src/import.rs:77-107`). Every 10j e2e import uses a 48 kHz VizDAW CAF written with `core_media::caf::CafWriter` (`audio_file`, `e2e_gpui.rs:2321`) into a 48 kHz project, or it asserts the H4 refusal ("resampling needs the system importer") on Linux. A depth-only conversion runs on Linux.
  - The trash: every e2e that saves after Compact or an undone import sets `VIZDAW_TRASH_DIR` inside its temp home, on both platforms. No test ever reaches the real Trash.
- **Every cargo command runs under a process-group alarm.** macOS has no `timeout`. Wrap every `cargo` call, including `fmt` and `clippy`, like this:
  ```
  perl -e '$t=shift;$p=fork;if(!$p){setpgrp(0,0);exec @ARGV}$SIG{ALRM}=sub{kill 9,-$p;exit 142};alarm $t;waitpid($p,0);exit($?>>8)' 1500 cargo test -p vizdaw-app
  ```
  - The first number is seconds. Use 1500 for a crate's tests or clippy, and 2400 for the e2e build plus run.
  - Exit 142 means it timed out. Treat that as a hang to diagnose, never as a pass, and never rerun it longer to get past it.
  - Leave nothing running. Never kill a process you did not start.
- **Before every commit:** `export PATH="$HOME/.cargo/bin:$PATH"`, then run each of these under the alarm:
  - `cargo fmt --all -- --check`
  - `cargo clippy --workspace --all-targets -- -D warnings`
  - the tests the task names

  CI stops at Format. Each task leaves the whole tree green. No task leaves a red test for a later one.
- **Disk:** `target/debug` fills the disk. When `df -h .` shows less than 20 GB free, run `cargo clean -p vizdaw-gpui -p vizdaw-app` before building.
- **Running the e2e on the Mac:** `cargo build -p vizdaw-gpui -p vizdaw-scan`, then `VIZDAW_E2E_APP=target/debug/vizdaw-gpui VIZDAW_AUDIO=offline cargo test -p vizctl --test e2e_gpui -- --ignored --exact <name>`. Both run under the alarm.
- **Safety:**
  - Never launch the app against the real home directory: tests use `temp_home()`.
  - No GUI or computer-use tools.
  - No test launches a real editor or file manager. The app and GPUI tests use `FakeNotesOpener` and a recording `Revealer`; the e2e reaches Song Notes only over the channel, which opens nothing.
  - Never commit `.DS_Store`, `.superpowers/`, generated FFI files, `target/` or brand assets. This slice adds no FFI.
- **Commit trailers:**
  ```
  Co-Authored-By: Claude Opus 5.5 <noreply@anthropic.com>
  Claude-Session: https://claude.ai/code/session_01F7df6grqTdqHgc2d2X359P
  ```
- **Seams:** no app or GPUI unit test opens a real session or touches the real disk outside a temp folder.
  - `media_fake()` (Task 1) is `editor_fake()` with three items:
    - 3 "kick": stereo, 96 000 frames at 48 kHz, Imported, uses 2, used 74.6;
    - 4 "spare": mono, 4 800 frames, Recorded, uses 0;
    - 5 "pad": stereo, Bounced, uses 0, offline `Changed`.

    Item 3's users are two regions on Song (3) › Chords (31), events 9 and 10, at ticks 0 and 61 440 (bars 1 and 2), with the fake's sequence and track names.
  - Edits are read through `f.calls()`: `rename_media(3,Kick 2)`, `remove_media(3)`, `compact_media`, `media_users(3)`, `media_file(3)`, `notes_path`, `co_producer_copies`, `remove_co_producer_copies([<names>])`. Pool reads are counted by `media_reads()`, not logged in `calls()` (10h Outcome 3: mixer tests compare `calls()` exactly).
  - A recording is started through the fake's `record()`. A drag is opened through the model's gesture API, never a private flag.
- **No pane leaks (10e Outcome 5).**
  - Every command acts on the document of the window it came from. A menu or key uses the key window's document. The pool window and the pane act on their own document. The channel uses the `window` argument's document. Never use `store.front()`.
  - While the pool window is key, the menu bar's commands act on its document, as the Modify panel's do (its `on_action` handlers, `modify_panel/mod.rs:377-412`, and `CloseWindow` at `:1107`).
  - A sheet or question belongs to the view that opened it. Its OK acts on that view's document, even if another window is key by then.
  - Each path has a test against a second document (Tasks 1, 3, 4 and 5).
- **No per-frame writes and no per-frame session reads (10e Outcome 6).**
  - Render and prepaint only read. The pool's rows are rebuilt in the view's `AppState` observer when `media_version()` moves, and held as `Vec<PoolRow>` (Ruling 5). Render never calls `media_rows()`, `media_users` or `media_file`.
  - Users and the file are read at the click that needs them.
  - A per-frame `cx.notify()` or `cx.defer` that always fires is a bug, even when the test does not hang.
- **Stale snapshots.** Every edit is built at action time, from rows read then.
  - An action on a row that went (an Undo removed the import) reaches the core, which refuses it; the failure is the action's alert, as Swift's `act` raised it (`M/MediaModel.swift:122-137`). Nothing else is touched.
  - Delete's question is answered against the users read at the answer, not at the ask (Ruling 6).
  - The Rename Media sheet sends the trimmed name only if it differs from the item's name read at OK (`:141-145`).
- **The gesture-serial guard.** No pool action and no 10j command runs while a drag is open. The pool's actions set the status `GESTURE_OPEN` and do nothing (`M/MediaModel.swift:124-127`). The channel's `media.compact` and `media.rename` answer `unavailable` `GESTURE_OPEN` before any call (`M/ControlCommands.swift:505,515`).
- **Linux menu-bar labels.** The Linux in-window menu bar has "Window", and 10j adds "Media Pool" and "Song Notes" to it. "Media Pool" is also the right pane's picker item and the pane's title (`panes.rs:299`). "Delete" and "Rename…" are words in other menus.
  - The e2e never finds a node by a bare label. It opens the pool with `window.media_pool` and finds it in `state.get windows` by `kind == "media_pool"`.
  - It finds the pool's buttons with `find_role(nodes, "button", …)` in the pool window's own `ui.tree`, and a row with `find_role(nodes, "row", <name>)`.
- **No wall-clock timing in tests.** No test asserts on elapsed time, uses a fixed sleep, or relies on a frame or a window event arriving within a deadline. GPUI tests advance with `run_until_parked`. The e2e waits on state with a deadline (`wait_for_state`, `wait_for_undo`, `wait_for_window_row`, up to `WAIT_MS`).
- **The look:** theme tokens only. The table follows the Plugin Manager's (`plugin_manager_window.rs:290-370`), the menus take `cascade_menu`'s chrome, and the sheets take `sheet_host`'s. The Offline cell uses `t.state_warning` and the warning glyph the relink sheet draws. `no_source_file_keeps_a_colour_literal` stays green.
- **Parallel slice 10i (Destinations) is implemented at the same time in another worktree.** Keep edits to these shared files small and additive, appended beside the 10h arms, and touch nothing else in them:
  - `crates/vizdaw-app/src/commands.rs` (the `Ran` fields and four routing arms)
  - `crates/vizdaw-app/src/session.rs` and `testing.rs` (new methods at the end of the trait, the impl and the fake)
  - `crates/vizdaw-gpui/src/menus.rs` (the Window menu and `routed`)
  - `crates/vizdaw-gpui/src/shell.rs` (two deferred opens and the pane's field)
  - `crates/vizdaw-gpui/src/control.rs` and `app_state.rs` (one open, one window kind)
  - `crates/vizdaw-gpui/tests/control.rs` and `tests/menus.rs` (append)
  - `crates/vizctl/tests/e2e_gpui.rs` (the two tests that exist, and one new test at the end)
  - the parity checklist, `docs/testing/manual-checks.md` (M35 and L41 only) and `docs/feature-backlog.md` (append)
- **Out of scope** (Ruling 1):
  - drag-in from the file manager (README 122) and the arrangement's region handles (119, 120);
  - Co-Producer itself: making copies, the Co-Producer socket and its e2e;
  - Settings › Co-Producer.
- **Review pace:** reviewers fix only crashes, data loss and wrong overwrites. Every other edge case goes to the backlog.

## Review Focus

1. **Delete removes regions the composer was not told about (data loss).** The question lists the regions read at Delete. Between the question and the answer, an Undo or the channel can add a region that uses the item. At Delete, the users are read again. When they differ from the listed ones, nothing is removed, and the status says `USERS_CHANGED` (Ruling 6). Cancel and Esc remove nothing.

   Tests: `delete_rechecks_its_users_at_the_answer` (Task 1) and `the_delete_question_keeps_its_window` (Task 4).
2. **The pool acts on its own document.** With two documents open and B key, A's pool window's Compact, Rename sheet and Delete act on A only. Edit › Undo with A's pool key undoes A's step. The pane acts on the document of the window that drew it.

   Tests: `the_pool_acts_on_its_own_document` (Task 1), `the_pool_window_acts_on_its_own_document` and `the_menus_follow_the_pool_window` (Task 3), `the_rename_sheet_keeps_its_window` (Task 4) and `the_pane_acts_on_its_own_document` (Task 5).
3. **The pool reads the session once per change.** An open pool window and pane draw from rows read when `media_version()` last moved. Three `cx.refresh()` rounds add no `media_reads()`. A failed read keeps the last rows, raises no alert, and is tried again at the next version (`M/MediaModel.swift:51-62`).

   Tests: `a_steady_pool_reads_nothing` (Task 3) and `a_failed_read_keeps_the_rows` (Task 1).
4. **Hostile channel arguments.** Each of these is refused before the core is called, and `calls()` gains nothing:
   - `media.rename` with `media` as `"3"`, `-1`, `1e30`, `true` or 999 999, which is `invalid_params` "media.rename: `media` must name a media item (see state.get media)" (`M/ControlCommands.swift:510`);
   - a `name` that is blank ("media.rename: the name is empty", `:513`), or that holds a NUL, a newline or a zero-width character (Ruling 8);
   - `window.media_pool`, `window.song_notes` or `media.compact` given any parameter.

   Tests: `media_commands_refuse_hostile_input` (Task 1) and `window_song_notes_takes_no_parameters` (Task 2).
5. **A pool whose document goes.** Closing the document, or quitting, closes its pool window with it (Ruling 3). The pane goes with its window. A sheet or question left open on the pool window goes with it and acts on nothing. No action reaches a closed document.

   Tests: `the_pool_window_closes_with_its_document` and `a_question_open_at_close_does_nothing` (Task 4).

---

### Task 1: The pool's rows, actions and Compact's offer in the app

**Files:**
- Create: `crates/vizdaw-app/src/media_pool.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`: `pub mod media_pool`.
  - `crates/vizdaw-app/src/commands.rs` (shared):
    - `Ran` gains `pub open_media_pool: bool` (Task 3 opens the window).
    - `enabled`, `perform_from_menu_in`, `is_on` and `run_in` route `MEDIA_POOL_COMMANDS` to `media_pool`, beside the `TAKE_COMMANDS` arms (`commands.rs:727`). `pub use crate::media_pool::MEDIA_POOL_COMMANDS`.
  - `crates/vizdaw-app/src/session.rs` (shared): `DocSession::{rename_media(media, name) -> Result<DocSnapshot, VizError>, remove_media(media) -> Result<DocSnapshot, VizError>, compact_media() -> Result<DocSnapshot, VizError>, media_users(media) -> Result<Vec<MediaUseRow>, VizError>, media_file(media) -> Result<String, VizError>, co_producer_copies() -> Result<Vec<CopyRow>, VizError>, remove_co_producer_copies(names: Vec<String>) -> Result<RemovedCopiesRow, VizError>}`; the `Session` impl forwards each.
  - `crates/vizdaw-app/src/testing.rs` (shared): `media_fake()`; on `FakeSession`, `set_media_users(media, rows)`, `set_pool_error(Option<VizError>)`, `set_copies(rows)`, `set_remove_problems(lines)`, `media_reads() -> usize`, and the `calls()` entries of the Global Constraints. `rename_media`, `remove_media` and `compact_media` change the fake's rows and bump nothing else.
- Test: `crates/vizdaw-app/tests/media_pool.rs` (new)

**Interfaces:**
- Consumes: `DocumentModel::{media_rows, media_version, relink, import_audio_at, select, set_selection, sequence_info, gesture_open, set_status, apply, refresh_selection}` and its `alert` and `media_version` fields (crate-visible), `arrangement::bar_at(tick, meter)` (`arrangement.rs:113`), `relink::reason_text`, `commands::{Ran, ran, check_names, from_viz}`, `editor::GESTURE_OPEN`, `core_model::lane::valid_name`.
- Produces (`media_pool.rs`, porting `M/MediaModel.swift` and `M/CopiesOffer.swift`):
  - `pub const MEDIA_POOL_COMMANDS: &[&str] = &["window.media_pool", "window.song_notes", "media.compact", "media.rename"]`. Until Task 2, `window.song_notes` answers `unavailable` "There is no command window.song_notes.".
  - **Constants** (cite each): the titles `RENAME_FAILED` "Rename Failed", `COMPACT_FAILED` "Compact Failed", `DELETE_FAILED` "Delete Failed" (`:144,149,178`); `NO_USERS` "No region uses this item." (`:209`); `BAD_MEDIA` (`M/ControlCommands.swift:510`); `EMPTY_NAME` (`:513`); `BAD_NAME` and `USERS_CHANGED` (Rulings 6 and 8).
  - `pub struct PoolRow { pub id: u64, pub name: String, pub duration: String, pub channels: String, pub origin: String, pub uses: u32, pub used: String, pub offline: String }` and `pub fn pool_row(r: &MediaRow) -> PoolRow` (`:81-87`): "Mono", "Stereo" or "<n> channels"; `used` is `format!("{:.0} %", used_percent)`; `offline` is `reason_text` or empty.
  - `pub fn duration(frames: u64, rate: u32) -> String` (`:90-96`): `m:ss.t`, or `h:mm:ss.t` from an hour on; a rate of 0 counts as 1.
  - `pub fn origin_text(o: MediaOriginRow) -> &'static str` (`:98-105`).
  - **The actions.** Each refuses during a drag with the status `GESTURE_OPEN`. Each applies the snapshot, re-reads the selection and bumps `media_version` (`act`, `:122-137`). A failure is the alert with its title.
    - `pub fn rename(doc, media: u64, name: &str) -> bool` (`:141-145`): trimmed; blank or unchanged does nothing. A name `valid_name` refuses sets the status `BAD_NAME` and calls nothing (Ruling 8).
    - `pub fn compact(doc) -> bool` (`:149`).
    - `pub fn compact_from_menu(doc, channel_on: bool) -> CompactOutcome` (`:155-165`), where `pub enum CompactOutcome { Failed, Done, Offer(CopiesOffer), Report(Vec<String>) }`. Under the channel, or with no copies, it is `Done`. A failed copies read is `Report(["Old Co-Producer copies could not be listed: <sentence>."])`.
    - `pub fn remove(doc, media: u64) -> bool` (`:177-181`). The caller drops the id from its own selection (Ruling 4).
    - `pub fn users(doc, media) -> Vec<MediaUseRow>`; an error is empty (`:183-186`).
    - `pub fn delete_question(doc, media) -> Option<DeleteQuestion>` (`:190-201`), where `pub struct DeleteQuestion { pub media: u64, pub text: String, pub users: Vec<u64> }` keeps the event ids listed. The text lists at most 8 places, then "… and <n> more".
    - `pub fn delete_answered(doc, q: &DeleteQuestion) -> bool` (Ruling 6): it reads `users` again and calls `remove` only if the event ids are the same set.
    - `pub fn select_users(doc, media)` (`:205-219`): with no users the status is `NO_USERS`; else it shows the first user's sequence and selects its regions there, with their tracks in order.
    - `pub fn unused(rows: &[PoolRow]) -> BTreeSet<u64>` (`:221`).
    - `pub fn import_into_pool(doc, paths: Vec<String>)` (`:234`): `import_audio_at(paths, None)`.
    - `pub fn file(doc, media) -> Option<String>` (`:237`).
  - **`pub struct CopiesOffer { pub rows: Vec<CopyChoice> }`**, with `pub struct CopyChoice { pub name: String, pub size: String, pub chosen: bool }`, porting `M/CopiesOffer.swift`:
    - `pub fn new(copies: &[CopyRow]) -> Option<CopiesOffer>`, `toggle(&mut self, name)`, `can_remove()`, `message()`;
    - `pub fn size(bytes: u64) -> String` (`:58-63`);
    - `pub fn remove(&self, doc) -> Vec<String>` (`:46-54`): the session's problem lines. With none chosen it asks nothing.
  - **`pub fn run(id, args, doc) -> Result<Ran, ControlError>`**, the channel (`M/ControlCommands.swift:492-493,504-516`):
    - `window.media_pool` takes no parameters and answers `Ran { open_media_pool: true, .. }`.
    - `media.compact` takes no parameters. A drag is `unavailable` `GESTURE_OPEN`. It calls `compact_media` and never offers copies. A core error is `from_viz` (Busy stays `busy`), with no alert (Ruling 10).
    - `media.rename` checks in Swift's order: no `name` is `ControlError::dialog("Rename Media", &["name"])`, then `media` (an integer naming a row of a fresh `media_rows()`), then a blank name, then `valid_name` (Ruling 8), then the drag. It answers the undo label "Rename Media"; an unchanged name answers with no new step.
  - `pub fn perform_from_menu(id, doc) -> Result<Ran, ControlError>`: `window.media_pool` sets `open_media_pool`; `media.compact` and `media.rename` are key-only (registry `key_only`) and answer `unavailable` "There is no command <id>.".
- [ ] **Step 1: Write the failing tests** in `media_pool.rs` (`media_fake()`). Port each by name, with every assertion:
  - `pool_rows_say_what_the_window_shows` (`T/MediaModelTests.swift:41-52`)
  - `rename_trims_and_skips_blank_or_unchanged_names` (`:54-66`)
  - `delete_asks_first_when_regions_use_the_item` (`:68-85`), with Song › Chords
  - `selecting_users_shows_their_sequence` (`:87-101`)
  - `select_unused_picks_items_without_regions` (`:103-109`)
  - `a_failed_read_keeps_the_rows` (`:28-39`), unless `tests/relink.rs` already pins it; then a `media_reads()` count: two reads at one version make one session read
  - every test of `T/CopiesOfferTests.swift`: `no_copies_no_offer`, `none_chosen_at_first`, `sizes_read_as_an_estimate`, `remove_sends_only_the_chosen`, `keep_all_removes_nothing`, `remove_selected_reports_its_problems` and `copies_offer_only_from_the_menu` (with `run("media.compact")` for Swift's `ControlCommands.run`)

  New:
  - `delete_rechecks_its_users_at_the_answer` (Review Focus 1): take the question on item 3, then `set_media_users(3, …)` with a third event. `delete_answered` is false, `calls()` has no `remove_media`, and the status is `USERS_CHANGED`. With the users unchanged it removes.
  - `pool_actions_wait_for_a_drag`: with a gesture open, `rename`, `compact`, `remove` and `compact_from_menu` call nothing, and the status is `GESTURE_OPEN`.
  - `media_commands_refuse_hostile_input` (Review Focus 4): every input listed there is refused with its code and text, and `calls()` is unchanged. `media.rename {media: 3, name: "Kick 2"}` answers undo "Rename Media" and calls `rename_media(3,Kick 2)`. No `name` names the dialog "Rename Media".
  - `the_pool_acts_on_its_own_document`: two models on two `media_fake()`s; `compact(A)` calls `compact_media` on A's fake only.
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test media_pool`. Expected: FAIL (no `media_pool` module).
- [ ] **Step 3: Implement.** Do every refusal before any call. Reuse `commands::{check_names, from_viz}` and `relink::reason_text`; read the meter through `sequence_info(seq)` for the bar numbers.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `media: the pool's rows, actions and Compact's offer in the app`.

### Task 2: Song Notes

**Files:**
- Create: `crates/vizdaw-app/src/song_notes.rs`, `crates/vizdaw-gpui/src/song_notes.rs`
- Modify:
  - `crates/vizdaw-app/src/lib.rs`, `crates/vizdaw-gpui/src/lib.rs`: the modules.
  - `crates/vizdaw-app/src/media_pool.rs`: `window.song_notes` goes to `song_notes::run` and `song_notes::from_menu`.
  - `crates/vizdaw-app/src/commands.rs` (shared): `Ran` gains `pub open_notes: Option<String>`.
  - `crates/vizdaw-app/src/session.rs`, `testing.rs` (shared): `DocSession::notes_path() -> Result<String, VizError>`; the fake answers `set_notes_path(Result<String, VizError>)`, default `Ok("/tmp/Song.vizdaw/Notes.md")`, and logs `notes_path`.
  - `crates/vizdaw-gpui/src/menus.rs` (shared): Window › Song Notes after Media Pool's place (`S/AppCommands.swift:166-172`), enabled with a document. `routed` takes `MEDIA_POOL_COMMANDS`. Update the comment at `menus.rs:871-873`.
  - `crates/vizdaw-gpui/src/shell.rs` (shared): after a menu run, `if let Some(p) = ran.open_notes`, defer `song_notes::launch(doc, p, cx)`.
- Test: `crates/vizdaw-app/tests/song_notes.rs` (new), `crates/vizdaw-gpui/tests/song_notes.rs` (new), `tests/menus.rs` (append)

**Interfaces:**
- Consumes: Task 1's routing; `alerts::{AlertItem, error_message}`; `plugin_manager::reveal_command_for` as the model for a per-platform command.
- Produces:
  - **`vizdaw-app` `song_notes.rs`** (ports `M/SongNotes.swift`):
    - `pub const COMMAND: &str = "window.song_notes"`, `pub const TITLE: &str = "Song Notes"` (`S/AppCommands.swift:168`, `M/SongNotes.swift:26`);
    - `pub fn not_opened(e: &VizError) -> String`: "Song notes could not be opened: <sentence>." (`:18`), and `pub fn no_app(path: &str) -> String`: "No app opened Notes.md. It is at <path>." (`:20`);
    - `pub fn sentence(e: &VizError) -> String` (`:42-45`): `error_message` without its closing full stop;
    - `pub trait NotesOpener: Send + Sync { fn open(&self, path: &str) -> bool; }`, with `FakeNotesOpener` (records paths and answers a scripted bool) and `LiveNotesOpener`. The live one runs `open_command_for(path, mac)` and answers whether it exited 0. That is `/usr/bin/open <path>` on macOS and `xdg-open <path>` elsewhere (Ruling 7).
    - `pub fn open(doc, opener: &dyn NotesOpener) -> Option<String>` (`:13-22`): the alert text, or `None`.
    - `pub fn from_menu(doc) -> Result<Ran, ControlError>`: reads `notes_path`. Success is `Ran { open_notes: Some(path), .. }`. A failure is the document's alert "Song Notes" `not_opened(e)` and a `Ran` with nothing to open.
    - `pub fn run(args, doc) -> Result<Ran, ControlError>` (`:31-38`): no parameters; the status is the path, and it opens nothing. A failure is `M/CoProducerCommands.swift:511-514`'s: `Busy` is `busy` with its message, anything else `failed` with `error_message`. No alert.
  - **`vizdaw-gpui` `song_notes.rs`:**
    - `pub struct NotesOpenerGlobal(pub Arc<dyn NotesOpener>)`, a `gpui::Global` set to `LiveNotesOpener` at launch. Tests set a fake.
    - `pub fn launch(doc: DocId, path: String, cx: &mut App)` runs the opener on `cx.background_spawn`. On `false` it posts `AlertItem("Song Notes", no_app(&path))` for `doc` and presents it. It never blocks the UI thread.
- [ ] **Step 1: Write the failing tests:**
  - `vizdaw-app/tests/song_notes.rs`: port `T/SongNotesTests.swift` by name, with every assertion: `opens_the_notes_file`, `no_app_opened_it_says_where_it_is`, `a_refused_notes_file_opens_nothing` and `over_the_channel_it_opens_nothing` (its refused half too).

    New:
    - `window_song_notes_takes_no_parameters` (Review Focus 4): `run` with `{"x": 1}` is `invalid_params`, and `calls()` has no `notes_path`.
    - `the_live_opener_command_is_per_platform`: `open_command_for("/a/Notes.md", true)` is `("/usr/bin/open", ["/a/Notes.md"])`, and with `false` it is `("xdg-open", ["/a/Notes.md"])`.
  - `vizdaw-gpui/tests/song_notes.rs`, with `FakeNotesOpener`:
    - `the_menu_item_opens_the_notes`: Window › Song Notes on a `media_fake()` window, then `run_until_parked`. The opener got "/tmp/Song.vizdaw/Notes.md", and no alert is up.
    - `no_app_is_the_windows_alert`: the opener answers false. The alert "Song Notes" says "No app opened Notes.md. It is at /tmp/Song.vizdaw/Notes.md.".
    - `a_refused_file_is_the_alert_and_opens_nothing`.
    - `song_notes_acts_on_the_key_windows_document`: two windows on two fakes, B key. Window › Song Notes reads B's `notes_path` only.
  - `menus.rs`, `the_window_menu_lists_the_pool_and_the_notes` (append): the Window menu is Mixer, Plugin Manager, Media Pool, Song Notes. With no document, Media Pool and Song Notes are disabled. (Media Pool's item is routed in this task; its window opens in Task 3, so this test checks the item only.)
- [ ] **Step 2: Run** `cargo test -p vizdaw-app --test song_notes` and `cargo test -p vizdaw-gpui --test song_notes --test menus`. Expected: FAIL.
- [ ] **Step 3: Implement.** The menu path reads the path on the UI thread (one small file op, as Swift did). Only the launch is off it.
- [ ] **Step 4: Run** `cargo test -p vizdaw-app` and `cargo test -p vizdaw-gpui`. Expected: PASS.
- [ ] **Step 5: Commit** `media: Window › Song Notes`.

### Task 3: The Media Pool window

**Files:**
- Create: `crates/vizdaw-gpui/src/media_pool/mod.rs`, `crates/vizdaw-gpui/src/media_pool/window.rs`
- Modify:
  - `crates/vizdaw-gpui/src/lib.rs`: `pub mod media_pool`.
  - `crates/vizdaw-gpui/src/app_state.rs` (shared):
    - `WindowKind::MediaPool`, named "media_pool".
    - `media_pool_of(doc) -> Option<&WindowEntry>`, and `media_pool_title(d)`: "Media Pool — <title>" (`S/MediaPoolWindow.swift:29`).
    - `WindowEntry::registry` downcasts `MediaPoolWindow`.
    - The title arm in the window-title function.
  - `crates/vizdaw-gpui/src/control.rs` (shared): after `run_in`, `if ran.open_media_pool`, call `media_pool::window::open_media_pool(doc, cx)`, as `open_modify_panel` is called (`control.rs:845-850`).
  - `crates/vizdaw-gpui/src/shell.rs` (shared): after a menu run, `if ran.open_media_pool`, defer the same.
- Test: `crates/vizdaw-gpui/tests/media_pool_window.rs` (new); `tests/control.rs` (append)

**Interfaces:**
- Consumes: Task 1 (`pool_row`, `PoolRow`, the actions, `unused`, `compact_from_menu`), `DocumentModel::{media_rows, media_version, relink_blocked, relink}`, `relink::{HELD_HELP, locate_label}`, `file_panels`' Locate and Import Audio panels (`sheets/relink.rs`, `file_menu.rs:120`), `plugin_manager::{REVEAL, Revealer, SystemRevealer}`, `cascade_menu::cascade`, the Modify panel's window and action wiring.
- Produces:
  - **`media_pool/mod.rs`**, shared by the window and the pane:
    - `pub struct PoolState { pub version: Option<u64>, pub rows: Vec<PoolRow>, pub selection: BTreeSet<u64>, pub anchor: Option<u64>, pub report: Vec<String>, pub menu: Option<RowMenu> }`.
    - `pub fn refresh(&mut self, d: &DocumentModel) -> bool`: rebuilds `rows` only when `d.media_version()` differs from `version`, and drops selected ids no row has. It is called from the view's `AppState` observer, never from render.
    - `pub fn selected(&self) -> Option<u64>`: the one selected id (`S/MediaPoolWindow.swift:46`).
    - Clicks: a plain click selects the row; `secondary-` click toggles it; shift-click extends from the anchor; a double-click is Select Regions (`:51-55`).
    - `pub enum PoolAction { SelectRegions(u64), SelectUnused, Compact, Rename(u64), Relink(u64), Reveal(u64), Import, Delete(u64), DismissReport }` and `pub const PoolLabels` for every button and item title, cited (`:71-84,153-175`). The compact pool's Compact item is "Compact (Remove Unused Items)" (`:157`), and the full pool's Compact has the help "Remove every item no region uses (one undo step). Their files go to the Trash on save." (`:75`).
    - `pub fn draw_table(state: &PoolState, compact: bool, scope: &mut RegistryScope, …) -> AnyElement`. Each row records `control_selected("row", name, true, Some(<cells joined by ", ">), selected)`. An offline cell records `text` "Offline: <reason>" (`:147`). The table records the group "Media items" (`:59`).
  - **`media_pool/window.rs`:**
    - `pub struct MediaPoolWindow`: doc, token, focus, registry, a `SheetHost`, `PoolState` and title.
    - `pub fn open_media_pool(doc: DocId, cx: &mut App)`: one window per document. A second call brings it to the front (`S/VizDAWApp.swift:253-254`, `WindowGroup(for: UUID)`). It is a normal (not floating) window of at least 620×280 (`:89`), opening at 720×360 centred on the document window. A failure is the alert "Window Failed". On activation it calls `focus_document(doc, token)`.
    - It closes itself when its document goes (Ruling 3), and its title follows renames and Save As.
    - The body is the full table, the report, a separator and the button row (`:49-87`).
    - The row's right-click menu is drawn with `cascade` and `id` "media-pool-row-menu".
    - The Delete and Backspace keys run Delete on the one selected item (`:56-58`).
    - The menu bar's actions route to its document as the Modify panel's do.
  - **The actions in this task:**
    - Select Regions, disabled without one selected.
    - Select Unused.
    - Compact: `compact_from_menu(doc, channel_on)`. Task 4 shows `Offer`; here `Report` lines go to `state.report`.
    - Relink…: disabled while `relink_blocked()`, with `HELD_HELP` as its help. It opens the Locate panel (`locate_label`) and calls `DocumentModel::relink`.
    - Reveal: `Revealer::reveal(file)`, recorded in tests.
    - Import…: the Import Audio panel, then `import_into_pool`.
    - Rename… and Delete are wired in Task 4. Until then they are disabled.
- [ ] **Step 1: Write the failing tests** in `media_pool_window.rs` (`media_fake()`):
  - `window_media_pool_opens_one_window` (README 123, 127): `window.media_pool` over the window's `RunCommand` opens one window of kind `MediaPool`, titled "Media Pool — <title>". A second run adds none and activates it.
  - `the_table_lists_every_column` (README 123): the rows "kick", "spare" and "pad" with values "0:02.0, Stereo, Imported, 2, 75 %" and "pad"'s Offline cell "Offline: Changed".
  - `select_unused_then_compact` (README 123): Select Unused selects 4 and 5. Compact calls `compact_media` once, and with no copies no sheet is up.
  - `select_regions_shows_the_sequence`: a double-click on "kick" calls `media_users(3)`, selects events 9 and 10 and shows Song.
  - `relink_is_off_while_a_merge_is_held`: the button is disabled with help `HELD_HELP`.
  - `reveal_shows_the_file`: Reveal on "kick" reveals `media_file(3)`'s answer. Its label is `REVEAL`.
  - `the_row_menu_lists_its_items`: a right-press on "spare" opens "media-pool-row-menu" with Select Regions, Rename…, Relink…, `REVEAL`, a separator and Delete.
  - `the_pool_window_acts_on_its_own_document` (Review Focus 2): two documents, A's pool open, B's document window activated last. A's pool's Compact calls `compact_media` on A's fake only.
  - `the_menus_follow_the_pool_window` (Review Focus 2): with A's pool key, Edit › Undo undoes on A's fake.
  - `a_steady_pool_reads_nothing` (Review Focus 3): after `run_until_parked`, three `cx.refresh()` rounds leave `media_reads()` unchanged. After a rename bumps the version, the rows show the new name after one read.
  - `control.rs` (append), `media_commands_answer_on_the_channel`:
    - `window.media_pool` opens the window, and `state.get windows` lists it as `media_pool`;
    - `media.compact` answers undo "Compact Media" with no sheet up;
    - `media.rename {media: 3}` names the dialog "Rename Media".
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test media_pool_window --test control`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `modify_panel/mod.rs:1327-1399` for opening and its observer for closing and titles. Follow `plugin_manager_window.rs` for the table.
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `media: the Media Pool window`.

### Task 4: Rename Media, the Delete question and the copies offer

**Files:**
- Create: `crates/vizdaw-gpui/src/sheets/rename_media.rs`, `crates/vizdaw-gpui/src/sheets/copies_offer.rs`
- Modify:
  - `crates/vizdaw-gpui/src/sheets/mod.rs`: the two modules.
  - `crates/vizdaw-gpui/src/media_pool/window.rs`: Rename… and Delete enabled; `Offer` shows the offer sheet; the report with its Dismiss.
- Test: `crates/vizdaw-gpui/tests/media_pool_sheets.rs` (new)

**Interfaces:**
- Consumes: Task 1 (`rename`, `delete_question`, `delete_answered`, `CopiesOffer`), Task 3's window and its `SheetHost`, `sheet_host::{Sheet, SheetButton, ButtonRole, Ask, AskSheet}`, `text_input::TextInput`.
- Produces:
  - **`sheets/rename_media.rs`** (`S/MediaPoolWindow.swift:177-184`):
    - the title "Rename Media", the message "A new name for “<name>”:", one `TextInput` labelled "Media name" holding the name, and "Cancel" and "Rename" (default);
    - OK calls `media_pool::rename` on the sheet's own document;
    - `pub fn sheet(doc: DocId, media: u64, name: &str, cx) -> Box<dyn Sheet>`, so the pane's document window shows the same sheet (Task 5).
  - **The Delete question** (`:196-201`): when `delete_question` is `Some`, an `AskSheet` with the message "Delete Media", the question's text, and "Delete" (destructive) and "Cancel" (default and Esc). Delete runs `delete_answered` on the asking view's document. With no question it removes at once, as Swift did.
  - **`sheets/copies_offer.rs`** (`S/CopiesOfferSheet.swift`; plan 8b Ruling 8):
    - the title "Remove Old Co-Producer Copies?" and `offer.message()`;
    - one checkbox per copy labelled "<name>, <size>" (`:42`), in a list labelled "Old Co-Producer copies" (`:48`), 520 wide (`:68`);
    - "Keep All" (default and cancel) and "Remove Selected" (destructive, disabled until `can_remove`).
    - Remove Selected calls `offer.remove(doc)` and puts its lines in the view's report. Keep All sends nothing.
  - **The report** (`:100-118`): its lines in the caption style, labelled as one text, and a "Dismiss" button labelled "Dismiss the copies report" that clears it.
  - Under the control channel no sheet shows (`sheet_host`'s rule), and Compact never offers (Task 1).
- [ ] **Step 1: Write the failing tests** in `media_pool_sheets.rs`:
  - `rename_asks_in_a_sheet` (README 123): Rename… on "kick" shows "Rename Media" with "kick" in its field. Typing "Kick 2" and Return calls `rename_media(3,Kick 2)`. Esc sends nothing, and an unchanged name sends nothing.
  - `delete_asks_first_when_regions_use_the_item` (README 123): Delete on "kick" shows the question naming "Song › Chords, bar 1" and bar 2. Cancel removes nothing; Delete calls `remove_media(3)` and drops 3 from the selection. Delete on "spare" removes at once, with no question.
  - `the_copies_offer_after_compact` (README 354): with two copies, Compact shows "Remove Old Co-Producer Copies?" with none ticked and Remove Selected disabled. Keep All removes nothing. On a second Compact, tick the second row and Remove Selected: `remove_co_producer_copies([<second>])` is called, and the scripted problem line shows in the report until Dismiss.
  - `the_rename_sheet_keeps_its_window` (Review Focus 2): open the sheet on A's pool, activate B's window, then type and Return in A's sheet. A's fake has the rename, and B's has none.
  - `the_delete_question_keeps_its_window` (Review Focus 1): the same with Delete on A's "kick". Then, with the users changed before the answer, Delete removes nothing and A's status says `USERS_CHANGED`.
  - `the_pool_window_closes_with_its_document` (Review Focus 5): closing A's document closes A's pool window, and `state.get windows` has no `media_pool` row.
  - `a_question_open_at_close_does_nothing` (Review Focus 5): with the Delete question up, close the document; no call reaches either fake, and nothing panics.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test media_pool_sheets`. Expected: FAIL.
- [ ] **Step 3: Implement.** Follow `sheets/rename_take.rs` for the sheet. Host it in the pool window through the `SheetHost` crate helpers, with the same key routing and `sheet_owner(token)` text-editing owner `DocumentWindow` uses (`sheet_host.rs:227-440`).
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `media: Rename Media, the Delete question and the copies offer`.

### Task 5: The right pane's Media Pool view

**Files:**
- Create: `crates/vizdaw-gpui/src/media_pool/pane.rs`
- Modify:
  - `crates/vizdaw-gpui/src/panes.rs`: `content` draws the pane for `PaneView::MediaPool` (`panes.rs:797-806`). `note` no longer says "Media Pool comes in a later version.".
  - `crates/vizdaw-gpui/src/shell.rs` (shared): `DocumentWindow` gains `media_pool: Entity<MediaPoolPane>`, made in `new` and refreshed from the observer only while the right pane shows the view.
- Test: `crates/vizdaw-gpui/tests/media_pool_pane.rs` (new); update `tests/panes.rs` only where it asserts the Media Pool note.

**Interfaces:**
- Consumes: Tasks 3 and 4 (`PoolState`, `draw_table(…, compact: true, …)`, `PoolAction`, `rename_media::sheet`, the Delete question, `copies_offer`); `DocumentWindow::show_sheet`.
- Produces:
  - `pub struct MediaPoolPane { state: PoolState, actions_open: bool }`. It draws Name, Duration and Offline, then the report, then the "Actions" menu button (`S/MediaPoolWindow.swift:62-68,121-127`).
  - The Actions items are Select Regions, Select Unused, "Compact (Remove Unused Items)", a separator, Rename…, Relink…, `REVEAL`, Import…, a separator, and Delete (`:152-166`). They have the same enabling as the window's buttons.
  - Sheets and questions show on the document window that holds the pane.
- [ ] **Step 1: Write the failing tests** in `media_pool_pane.rs`:
  - `the_right_pane_shows_the_compact_pool` (README 204): with the right pane on Media Pool, the rows "kick", "spare" and "pad" show three cells each, and the "Actions" button is there.
  - `the_actions_menu_lists_the_pools_actions`: opening Actions lists the items above. Compact (Remove Unused Items) calls `compact_media`.
  - `rename_from_the_pane_uses_the_document_windows_sheet`: Rename… shows "Rename Media" on the document window, and Return renames.
  - `the_pane_acts_on_its_own_document` (Review Focus 2): two windows, each with the pane, B key. A's pane's Compact calls A's fake only.
  - `a_hidden_pane_reads_nothing`: with the right pane on Markers, a media version bump adds no `media_reads()`.
- [ ] **Step 2: Run** `cargo test -p vizdaw-gpui --test media_pool_pane`. Expected: FAIL.
- [ ] **Step 3: Implement.** The pane sets no minimum size (`:89`). Its Actions menu is a `cascade` with `id` "media-pool-actions".
- [ ] **Step 4: Run** `cargo test -p vizdaw-gpui` and `cargo test -p vizdaw-app`. Expected: PASS.
- [ ] **Step 5: Commit** `media: the right pane's Media Pool`.

### Task 6: The e2e

**Files:**
- Modify: `crates/vizctl/tests/e2e_gpui.rs` (shared). Change only the two tests named below, and append the new test at the end of the file. Reuse these helpers:
  - `App::start_with` 63, `find_node` 146, `labelled_like` 157, `wait_for_state` 190, `window_numbers` 227, `audio_file` 2321, `wait_for_undo` 919
  - `find_role` 4427, `wait_for_window_row` 6318, `audio_editor_nodes` 6430, `in_audio_editor` 6446, `select_region_by_element` 6792
- Test: the same file.

**Interfaces:**
- Consumes: Tasks 1–5.
- [ ] **Step 1: Complete the two ported tests and write the new one.** Each is `#[ignore = "needs a window server and VIZDAW_E2E_APP"]`, with a temp home.
  - **`gpui_audio_import_plays_and_reports_media`** (`e2e_gpui.rs:2407`):
    - On Linux, assert the 44.1 kHz refusal as now, then go on with the demo half instead of returning (Ruling 12). The demo is 48 kHz and the tone a 48 kHz CAF, so the import, the playback and the depth-only conversion run there.
    - Restore the skipped audio editor step (Swift `e2e.rs:707-750`, now that 10f is in). Select the tone's region by its element (`select_region_by_element`), then run `editors.audio_editor`. Each control Swift lists lies inside the pane and the window: "Audio Editor", "Region Gain", "Fade In Length", "Fade Out Length", "Region Start", "Region Length", "Normalize Peak", "Normalize", "Zoom Out", "Zoom In", "Fit Region", "Shorter Waveform" and "Taller Waveform". Find each through `audio_editor_nodes`, never by a bare label. Where a GPUI label differs, use 10f's label and say so in a comment.
  - **`gpui_relinks_imported_media`** (`e2e_gpui.rs:2532`):
    - The edit that drops the redo history is Swift's again: `media.rename {media, name: "Tone"}`, with undo "Rename Media", in place of `track.new_audio`.
    - After the relink, the item is `("Tone", "Media/tone 2.caf", false)`, as Swift's.
    - Then the pool by ID (Swift `e2e.rs:964-982`): `window.media_pool`, and `wait_for_window_row(app, "media pool", |w| w["kind"] == "media_pool")`.
    - It keeps `VIZDAW_TRASH_DIR` on both platforms.
  - **`gpui_media_pool_and_song_notes_over_the_channel`** (new, appended; Ruling 11). Start with `VIZDAW_TRASH_DIR` in the temp home, then:
    1. **The pool.** The demo; `tone.caf` (96 000 frames) at `seq`, tick 0; `extra.caf` (4 800 frames) with no `seq`, into the pool only. `state.get media`: "extra" has `uses` 0.
    2. **Rename.** `media.rename`:
       - with no `name`, it names the dialog "Rename Media";
       - `media: 999999` is `invalid_params`;
       - `name: "  "` is `invalid_params` "media.rename: the name is empty";
       - `name: "a\u{0}b"` is `invalid_params`;
       - `{media: <tone>, name: " Tone "}` answers undo "Rename Media", and the item is "Tone".
    3. **The window.**
       - `window.media_pool` opens one window of kind `media_pool`, titled "Media Pool — <title>", and a second call adds none.
       - In its own `ui.tree`, the row "extra" is there (`find_role(…, "row", "extra")`).
       - `ui.click` its button "Select Unused", then its button "Compact". Then `wait_for_undo("Compact Media")`; `state.get media` has no "extra", and the pool's tree has no sheet (no offer under the channel).
    4. **Compact over the channel.**
       - `edit.undo` brings "extra" back.
       - `media.compact` answers undo "Compact Media".
       - `media.compact {"x": 1}` is `invalid_params`.
       - Save As a package, make one more edit (`media.rename` back to "tone"), remove the package's `Autosave` folder as `gpui_relinks_imported_media` does, then Save. `Media/extra.caf` is gone from the package, and the trash folder holds it.
    5. **Song Notes.** `window.song_notes` answers a `status` path ending in `/Notes.md` inside the package. The file exists and starts with "# ". No window was added: `window_numbers` is the pool and the document only.
    6. **Close.** `file.close` with `discard: true` on the document: `state.get windows` lists no `media_pool` row.
- [ ] **Step 2: Run** each e2e on the Mac (the Global Constraints command, under the 2400-second alarm). Expected: PASS. When a step fails for an app reason, fix the app with a test that fails first, not the e2e.
- [ ] **Step 3: Commit** `e2e: the Media Pool, Rename Media, Compact and Song Notes`.

### Task 7: The checklist, manual checks and backlog

**Files:**
- Modify:
  - `docs/superpowers/specs/2026-11-22-parity-checklist.md`
  - `docs/testing/manual-checks.md`
  - `docs/feature-backlog.md`

- [ ] **Step 1: Checklist** (Mac cells only; the Linux cells are the controller's post-CI tick):
  - Commands `window.media_pool`, `window.song_notes`, `media.compact`, `media.rename` (:204-205, :315-316): each "S10j (`<app test>`, `gpui_media_pool_and_song_notes_over_the_channel`)".
  - Windows: "Media Pool" (:391) "S10j (window and right pane; on screen: M35)"; "Song Notes" (:393) "S10j (`song_notes` tests; the channel answers the path; on screen: M35)".
  - Sheets: "Remove Old Co-Producer Copies?" (:436) "S10j (`the_copies_offer_after_compact`; never under the channel; on screen: M35)". `RelinkSheet` (:417): "S7 (sheet), S10j (Relink… from the pool; `gpui_relinks_imported_media`)".
  - e2e: `audio_import_plays_and_reports_media` (:547) "S10j (`gpui_audio_import_plays_and_reports_media`, every step; Linux: the 44.1 kHz import refused until H4, the rest runs)". `regions_normalize_relink_and_trash` (:548) "S10g (Normalize half: `gpui_regions_normalize_and_fade_to_cursor`), S10j (relink, trash and the Media Pool: `gpui_relinks_imported_media`)".
  - README headings:
    - "Audio playback (plan 5a)" (:509): "S7 (import, formats, convert), S10j (`gpui_audio_import_plays_and_reports_media` complete; by hand: M35)".
    - "Regions in the editors (plan 5b)" (:510): append "; S10j (123–125, 127–128: the Media Pool, relink and retention; by hand: M35; drag-in 122 and the region handles 119–120: later)".
    - "Window, main views and panes (plan 7a)" (:520): "S10j (step 204's Media Pool view only; the rest: open)".
  - README 345 and 354–355 sit under no heading of their own (10h Task 7). Add no row; M35 covers them.
- [ ] **Step 2: Manual checks.** The numbers are M35 and L41 (10i takes M34 and L40).
  - **M35 (Mac)**, README 110–113 and 117 (by ear), 123–125, 127–128, 204's Media Pool, 345 and 354–355, in the GPUI app:
    - Window › Media Pool: the seven columns. Then Select Unused, Compact and Undo; Rename… (Return, then Esc); Reveal in Finder; Import…; Delete on an item in use (Cancel, then Delete) and on an unused one; a double-click on a row; Relink… after moving a file out of the package.
    - Retention: import, Undo, Save (the file stays); one more edit and Save (the file is in the Trash; Put Back restores it).
    - With a song that has Co-Producer copies: Compact, then Keep All; Compact again, tick one and Remove Selected.
    - The right pane's Media Pool and its Actions menu.
    - Window › Song Notes on a saved song and on an untitled one.
    - Each of the six themes with the pool open.
  - **L41 (Linux, XWayland):**
    - Window › Media Pool and Song Notes are in the in-window bar;
    - the pool opens as a free window and closes with its project;
    - the row menu opens at the pointer;
    - Rename Media takes Return and Esc;
    - Show in Files opens the folder;
    - Song Notes opens `Notes.md` in the desktop's editor (`xdg-open`), and with no handler set the alert says where the file is;
    - Compact then Save moves the file to the Trash. Until H4 it stays, with the problem line `<path>: not moved to the Trash (this platform has no Trash support yet)`: note which.
- [ ] **Step 3: Backlog:**
  - New row "Drag-in of audio files from the file manager in GPUI" (README 122).
  - New row "A pool window that outlives its project", only if the owner rejects Ruling 3.
  - New row "Linux Trash for media retention", pointing at H4 (Step 2's last check), if it is not already under the H4 gap.
  - Add a "GPUI slice 10j: review leftovers" row for the minors found in review.
- [ ] **Step 4: Fill the Outcome** section of this plan (tasks, commit range, controller rulings), as 10h's.
- [ ] **Step 5: Commit** `docs: slice 10j checklist, manual checks and backlog`.

## Rulings made while planning

1. **The slice is the Media Pool (window and pane) with its three sheets, Song Notes, the four commands and the two e2e rows.** Drag-in (README 122) and the region handles stay with the arrangement slice. Co-Producer's copies are proven by GPUI tests on the fake, since the Co-Producer socket is not ported. Cost if wrong: README 122 waits, and no e2e makes a real copy.
2. **The pool window is its own view and window kind, as the Modify panel is.** It is not a `DocumentWindow`: it has no transport bar and no in-window menu bar, and it hosts its own `SheetHost`. It keeps `shell.rs` free of a new window kind, which 10i also edits. Cost if wrong: on Linux the pool window has no in-window menu bar, so Edit › Undo is reached from the document window (L41 checks the keys).
3. **The pool window closes with its document.** (owner confirmed 2026-12-01) Swift's `WindowGroup` kept a window with "No Document" (`S/MediaPoolWindow.swift:30-34`). GPUI's per-document windows (Mixer, Modify panel, editor windows) all close with their document. Cost if wrong: a closed project's pool vanishes rather than showing "No Document".
4. **The pool's selection belongs to each view.** (owner confirmed 2026-12-01) Swift's `MediaModel.selection` was shared by the window and the pane. Here the window and the pane each keep their own, and an id that leaves the rows leaves the selection. This keeps the selection out of `DocumentModel`. Cost if wrong: a row selected in the window is not selected in the pane.
5. **The rows are read once per media version, in the view's observer**, never in render. Swift read in `body` behind a version cache. Here a failed read would retry every frame, so the view keeps its rows and tries again at the next version. Cost if wrong: a pool whose first read failed stays empty until the next media change.
6. **Delete checks its users again at the answer.** (owner confirmed 2026-12-01) Swift's question was modal, so nothing changed in between. A GPUI sheet is not app-modal, so the channel or another window can add a region in between. When the users differ, nothing is removed, and the status says `USERS_CHANGED` = "The regions using “<name>” changed; choose Delete again." (new text). Cost if wrong: one more click after a rare race.
7. **Song Notes opens `Notes.md` with `/usr/bin/open` on macOS and `xdg-open` on Linux**, off the UI thread. An exit other than 0 is the late alert "Song Notes" with Swift's "No app opened Notes.md. It is at <path>.". (owner confirmed 2026-12-01) Swift used `NSWorkspace.open`'s answer. GPUI's `open_with_system` reports nothing. Cost if wrong: on a Linux desktop whose `xdg-open` exits 0 without an editor, no alert shows.
8. **A media name is checked with `core_model::lane::valid_name`.** (owner confirmed 2026-12-01) Swift sent any non-blank name. A name with a control or zero-width character is now `invalid_params` "media.rename: a media name cannot hold control characters." on the channel, and the status line's text from the sheet. Cost if wrong: such names, which only a script could type, are refused.
9. **`window.media_pool`, `window.song_notes` and `media.compact` refuse parameters** (`check_names`, the GPUI rule since 7a). Swift ignored extras.
10. **The channel's `media.compact` and `media.rename` answer core errors, and raise no alert.** `Busy` stays `busy`, as in 10h's take commands. The pool's buttons raise Swift's alerts ("Compact Failed", "Rename Failed", "Delete Failed"). Swift raised the alert on both paths, and the channel then read it as a failure. The answer is the same; only the stray alert goes.
11. **`gpui_media_pool_and_song_notes_over_the_channel` is new.** Swift covered `window.media_pool` in `regions_normalize_relink_and_trash` and Song Notes in a Co-Producer MCP e2e that this slice does not port. Its Song Notes step uses the channel, which never launches an editor.
12. **The import e2e runs its demo half on Linux.** It asserts the 44.1 kHz refusal (H4), then imports a 48 kHz CAF into the 48 kHz demo and converts to 32-bit float. Both run without a resampler (`CafImporter`, `core-media/src/import.rs:77-107`). Cost if wrong: none; a failure there is a real Linux bug.
13. **Reveal uses the Plugin Manager's `Revealer` and label**: "Reveal in Finder" on macOS, "Show in Files" elsewhere (`plugin_manager.rs:31-37,192-221`).
14. **The core is not changed.** Every call exists (Architecture).

## Controller decisions

- Ruling 3: the pool window closes with its project. Confirm, or ask for Swift's "No Document" window.
- Ruling 4: the window and the pane keep their own selections. Confirm, or ask for one shared selection.
- Ruling 6: Delete re-checks its users at the answer, with a new status line. Confirm.
- Ruling 7: Song Notes on Linux uses `xdg-open`. Confirm.
- Ruling 8: media names with control or zero-width characters are refused. Confirm.

## Outcome (2026-12-01)

Seven tasks, in the commits 001a408b..HEAD (Task 1 to 8c4fc29c, Task 2 to 387ac2d8, Task 3 to 6b21be29, Task 4 to dd3c74eb with one fix round, Task 5 to 3f4ede8d, Task 6 to b87a751b with one fix round, then this docs commit), each task reviewed; every review clean after its fix rounds. The owner confirmed Rulings 3, 4, 6, 7 and 8 on 2026-12-01, so the backlog has no "A pool window that outlives its project" row. Controller rulings, with their cost if wrong:

1. Task 1: `DeleteQuestion.name`, `users_changed` and `sentence()` deviate from the brief and were accepted; `delete_question` returns None for an unknown id as well as for no users, so Task 3 checks the row exists first. Cost if wrong: none.
2. Task 2: `sentence()` lives in `song_notes.rs` as the single copy, as the brief places it. Cost if wrong: one function's home.
3. Task 3: the pool copies about 150 lines from the Modify panel (`forward`, `forwarded`, `open`, the observer), and `MEDIA_POOL_CONTEXT` reuses the `ModifyPanel` bindings to avoid binding changes. A shared helper would edit the Modify panel and the menus, which slice 10i edits in parallel, so it went to the backlog and the final review. Cost if wrong: an action added to the panel's forward list later does not reach the document from the pool.
4. Task 3: the Delete and Backspace handler ignored `SHEETS_WIRED`; this was carried into Task 4, which gated the key path with the button and removed `SHEETS_WIRED`. Cost if wrong: none.
5. Task 4: the None-path guard in the window's Delete path had no GPUI test, so one was added and `a_question_open_at_close_does_nothing` was strengthened. Cost if wrong: none.
6. Task 5: the action bodies moved into `media_pool/mod.rs` behind a `PoolView` trait, so the window and the pane share the Delete guard; the review confirmed it identical to Task 4's, line for line. The pane lacks Swift's row right-click menu and Delete key (backlog). Cost if wrong: the pane has only the Actions menu for those.
7. Task 6: the retention e2e closes and reopens the project before its Trash assert, because the undo history retains `extra.caf` (confirmed by core-ffi `tests/retention.rs`) and `file.close` has no discard; the dropped `px > 0.0` assert was restored. Cost if wrong: none.
8. Task 7: the Linux checklist cells stay empty for the controller's post-CI tick; "Drag-in of audio files from the file manager in GPUI" and "Linux Trash for media retention" are new backlog rows (H4 was not in the backlog); the minors went to "GPUI slice 10j: review leftovers". Cost if wrong: none.
