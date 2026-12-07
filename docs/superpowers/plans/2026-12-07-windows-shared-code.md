# Windows step 1: the shared code builds and tests on Windows — Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** The 15 platform-neutral crates build, pass `clippy -D warnings`, and pass their tests on `x86_64-pc-windows-msvc`, and a `windows-latest` CI job keeps it so.

**Architecture:**
- A new zero-dependency-on-us crate, `core-fsafe`, holds the file-safety idiom that is repeated in about 8 places today (regular-file open, private folders and files, owner checks, file identity, positioned reads). Its Unix arms are today's code, moved unchanged.
- The control channel keeps one code path by using **AF_UNIX sockets on Windows too** (Windows 10 1803+), through `uds_windows`.
- A narrow `platform-windows` crate takes the system services the shared code calls (trash, reveal, main-thread check).
- VST3 and CLAP plug-ins load as Windows DLLs, and the test plug-ins are built as real Windows bundles.

**Tech Stack:** Rust 2024 (MSRV 1.86), MSVC toolchain, `windows-sys`, `uds_windows`, `libloading`, GitHub Actions `windows-latest`.

**Spec:** `docs/superpowers/specs/2026-12-07-windows-shared-code-design.md` (approved 2026-12-07). Sizing: `docs/superpowers/plans/2026-12-07-windows-sizing.md` (every error site the throwaway check found, with its category; read it before each task).

**Branch:** `next-27.2`, cut from `next` (the owner OKs the first push). Every task branches from `next-27.2`, and the slice PR targets `next-27.2`, never `main`.

## Global Constraints

- **In scope:** core-model, core-editor, core-media, core-engine, core-io, core-synth, core-surface, core-control, core-host, core-ffi, vizdaw-app, vizdaw-mcp, vizctl, vizdaw-play, test-plugins, plus the new `core-fsafe` and `platform-windows`.
- **Out of scope:** platform-macos, platform-linux, vizdaw-gpui, vizdaw-scan and uniffi-bindgen. They must not be made to build on Windows.
- **Mac and Linux behaviour must not change.**
  - Every Unix arm moved into `core-fsafe` is today's code, byte-for-byte in effect.
  - No existing Mac or Linux test is edited to pass. Moving a test to call the new helper is allowed; changing its assertions is not.
- **No silent stubs.** A Windows path either works and is tested, or returns `io::ErrorKind::Unsupported` (or the module's own error type) with the message `"<what> is not available on Windows yet"`. Each one goes in the gap table (Task 8).
- **Skipping tests:** a test skipped on Windows uses `#[cfg_attr(windows, ignore = "<reason>")]`, never a whole-file `#![cfg(unix)]`. Every skip appears in the gap table.
  - Exception: a file that only tests a Unix facility, such as a Unix-socket `PermissionsExt` test, may be `#![cfg(unix)]`. It needs a one-line reason comment and a gap-table row.
- **Toolchain:** `x86_64-pc-windows-msvc`. The workspace MSRV stays at `rust-version = "1.86"`.
- **Control channel:** only the user who started VizDAW may connect. On Windows that is enforced by the private folder's access list (owner SID only, protected, not inherited).
- **Per-user folders on Windows:**
  - `%APPDATA%\VizDAW` holds settings and catalogs;
  - `%LOCALAPPDATA%\VizDAW` holds caches, logs, the trace and the control socket's folder;
  - both come from `SHGetKnownFolderPath` (`FOLDERID_RoamingAppData`, `FOLDERID_LocalAppData`).
- **Plug-in folders on Windows:**
  - `%COMMONPROGRAMFILES%\VST3` and `%COMMONPROGRAMFILES%\CLAP`, both from `FOLDERID_ProgramFilesCommon`;
  - the user's CLAP folder, `FOLDERID_LocalAppData` + `Programs\Common\CLAP`;
  - `CLAP_PATH`, split on `;`.
  - VST3 binaries are at `<Name>.vst3\Contents\x86_64-win\<Name>.vst3`.
- **Formatting:** `cargo fmt --check` must pass before every push. CI stops at fmt.
- **CI:**
  - The fork-PR approval setting is never loosened.
  - The Windows job is hosted `windows-latest` only; the lab PC is never a runner.
  - The Mac and Linux jobs' steps are unchanged.
- **Repo text:** no vendor, DAW or brand names in repo text. Plug-ins are "plug-in A/B/C/D".
- **Commits:** end with the session's `Co-Authored-By` and `Claude-Session` lines.
- **Mac builds:** `df -h ~` before them; clear target dSYMs at about 150 GB free.

## Review Focus

1. **Saving while the old file is open elsewhere.**
   - On Windows, renaming over or deleting a file another process holds open fails with a sharing violation; on Unix it doesn't.
   - A save while the previous project file is open for reading must still succeed, or fail with a clear message and **lose nothing**.
   - Test: Task 3, `save_over_a_file_open_for_reading`.
2. **A control folder that already exists with a wider access list,** for example one left by another account or created by an installer.
   - It must be refused, never reused.
   - Test: Task 2, `verify_private_dir_refuses_an_inherited_acl`.
3. **Paths:**
   - Non-ASCII paths and paths longer than 260 characters in `open_regular` and private folders must work.
   - Test: Task 2, `open_regular_opens_a_long_unicode_path`.
4. **Project files saved on Windows:**
   - They must store relative media paths with `/`, so the same project opens on Mac and Linux, and a Mac-saved project opens on Windows.
   - Test: Task 3, `a_windows_relative_path_is_saved_with_slashes`.
5. **Test fixtures and golden text:**
   - They must be byte-identical on a Windows checkout, with no CRLF conversion.
   - Text VizDAW writes (project XML, exports, reports) uses `\n` on every platform, as today.
   - Test: Task 1's `.gitattributes`, plus Task 8's full Windows test run of the golden-file tests.

---

### Task 1: The Windows CI job (check only), line endings, and the trivial fixes

**Files:**
- Modify: `.github/workflows/ci.yml`, adding a new job `windows`.
- Create: `.gitattributes`
- Modify: `crates/test-plugins/src/vst3_module.rs:772`, `crates/core-host/src/vst3/ffi.rs:1205`. On these lines `BusFlags_::kDefaultActive` is `i32` on Windows and `u32` elsewhere.
- Modify: `crates/core-media/src/overview.rs:61-66`. The `Stamp` there comes from `mtime`/`mtime_nsec`.

**Interfaces:**
- Produces: CI job id `windows`, display name `windows-latest`.

- [ ] **Step 1: `.gitattributes`.** Add `* text=auto eol=lf`, plus `binary` for every fixture extension found under `crates/*/tests/` and `crates/*/testdata/`, among them `*.wav *.aif *.aiff *.caf *.mid *.midi2 *.vizdaw *.zip *.omf *.aaf *.sf2 *.png *.mp4 *.m4a *.flac`. Run `git ls-files --eol | grep -v 'i/lf\|i/-text'` and confirm it prints nothing unexpected.
- [ ] **Step 2: The `windows` job.**
  - It runs on `windows-latest`.
  - It uses the same `actions/checkout`, toolchain and cache steps as the Linux job, without that job's apt steps or Multi-Q build.
  - It runs `cargo check --target x86_64-pc-windows-msvc --all-targets -p <each in-scope crate>`, with **`continue-on-error: true`** for now. Task 8 makes it gating.
- [ ] **Step 3: The `kDefaultActive` comparisons.** Compare through `as u32` on the constant, so both platforms type-check. Keep `Stamp`'s Unix arm as it is. Add a `#[cfg(windows)]` arm built from `metadata.modified()?.duration_since(UNIX_EPOCH)`, with the same seconds and nanoseconds fields.
- [ ] **Step 4: Verify.**
  - `cargo test -p core-media -p core-host -p test-plugins` passes on the Mac.
  - `cargo check -p test-plugins -p core-host --target x86_64-pc-windows-msvc` shows no `kDefaultActive` error; other errors are expected.
  - Push, and confirm the `windows` job runs and shows the sizing report's error sites.
- [ ] **Step 5: Commit** with the message `ci: a Windows check job (not gating yet), .gitattributes, kDefaultActive and Stamp on Windows`.

### Task 2: `core-fsafe` — the file-safety idiom in one crate

**Files:**
- Create: `crates/core-fsafe/Cargo.toml`. It has no dependencies of ours. Add `libc` under `cfg(unix)`, and `windows-sys` under `cfg(windows)` with the features `Win32_Foundation`, `Win32_Storage_FileSystem`, `Win32_Security`, `Win32_Security_Authorization`, `Win32_System_Threading` and `Win32_UI_Shell`.
- Create: `crates/core-fsafe/src/lib.rs`, `src/unix.rs` and `src/windows.rs`.
- Test: `crates/core-fsafe/tests/fsafe.rs`

**Interfaces:**
- Produces (all `pub`, in `core_fsafe`):
  - `fn open_regular(path: &Path) -> io::Result<File>`
    - **Unix:** today's `core_model::file::open_regular` exactly (O_NOFOLLOW|O_NONBLOCK, then `is_file`).
    - **Windows:** `CreateFileW` with `FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS` off, and share mode read|write|delete. Refuse when the opened handle's attributes have `FILE_ATTRIBUTE_REPARSE_POINT`, or when `GetFileType` is not `FILE_TYPE_DISK`, or when it is not a regular file.
    - The error text is `"it is not a regular file"` on both.
  - `fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()>`
    - **Unix:** `FileExt::read_exact_at`.
    - **Windows:** a `seek_read` loop. It moves the file cursor; the doc comment says so.
  - `struct FileId(u64, u128)` with `fn file_id(file: &File) -> io::Result<FileId>`
    - **Unix:** `(dev, ino)`.
    - **Windows:** `GetFileInformationByHandleEx(FileIdInfo)`: volume serial and the 128-bit file id.
  - `fn create_private_dir(path: &Path) -> io::Result<()>`
    - **Unix:** `DirBuilder` with mode `0o700`.
    - **Windows:** create the folder, then set a protected DACL granting only the current user's SID full control (`SetNamedSecurityInfoW`, `PROTECTED_DACL_SECURITY_INFORMATION`).
  - `fn verify_private_dir(path: &Path) -> Result<(), PrivateError>`
    - **Unix:** today's checks. The owner is the effective uid, `mode & 0o077 == 0`, and it is not a link.
    - **Windows:** the owner SID is the current user's, the DACL is protected, and every ACE is for the current user's SID.
  - `enum PrivateError { NotADir, Link, WrongOwner, TooOpen, Io(io::Error) }`, with `Display` texts lifted from today's messages in `core-control/src/server.rs` `verify_dir`.
  - `fn create_private_file(path: &Path) -> io::Result<File>`
    - **Unix:** `create_new` and mode `0o600`.
    - **Windows:** `create_new`, then the same protected current-user-only DACL.
  - `fn owned_by_current_user(meta_path: &Path) -> io::Result<bool>`
  - `fn current_user() -> UserId`
    - **Unix:** `UserId(u32)` from `geteuid`.
    - **Windows:** the user SID string. The `PartialEq`/`Debug` derives work on both.

- [ ] **Step 1: Write the failing tests** in `tests/fsafe.rs`. Each runs on every platform unless marked.
  - `open_regular_refuses_a_link_and_a_dir`. Links use `std::os::{unix,windows}::fs::symlink*`. On Windows a symlink needs admin or Developer Mode, so if the symlink call fails with permission denied the test is skipped with `eprintln!`, not failed.
  - `open_regular_opens_a_long_unicode_path`: a path with `"ün🎵"` components, longer than 300 characters in total. It opens and reads back.
  - `read_exact_at_reads_at_an_offset`: write `0..=255u8`, then `read_exact_at(&f, &mut [0;4], 10)` returns `[10,11,12,13]`.
  - `file_id_is_stable_and_distinct`: two opens of one file are equal, and two files differ.
  - `a_private_dir_verifies`: `create_private_dir`, then `verify_private_dir` is `Ok`.
  - `verify_private_dir_refuses_a_world_readable_dir` (Unix): mode `0o755` gives `TooOpen`.
  - `verify_private_dir_refuses_an_inherited_acl` (Windows): a plain `create_dir_all` folder, whose ACL is inherited, gives `TooOpen`.
  - `a_private_file_is_private`: Unix mode `& 0o777 == 0o600`; on Windows its DACL has exactly one ACE, for `current_user()`.
- [ ] **Step 2:** Run `cargo test -p core-fsafe`. Expected: it fails to compile, because the functions are missing.
- [ ] **Step 3: Implement** the functions above. On Unix, **move** each body from where it lives today: `core-model/src/file.rs:885` and the `verify_dir`/`prepare` helpers in `core-control/src/server.rs:165-290`. Don't rewrite them.
- [ ] **Step 4: Verify.**
  - `cargo test -p core-fsafe` passes on the Mac and on the Linux box.
  - `cargo clippy -p core-fsafe --target x86_64-pc-windows-msvc -- -D warnings` is clean.
  - The Windows tests run in Task 8's job, or on the lab PC if it is set up.
- [ ] **Step 5: Commit** with the message `feat(core-fsafe): one crate for regular-file opens, private folders and file identity`.

### Task 3: Use `core-fsafe` everywhere the idiom is repeated

**Files:** every (a)/(b) site listed in the sizing report under:
- core-model: `file.rs:886`; the function stays as a thin `pub use`-style wrapper, so its callers don't change.
- core-media: `caf.rs`, `decode.rs`, `import.rs`, `mp4_trim.rs` (`read_at`), and `import.rs:226`, `wav.rs:181` (`open_regular`).
- core-ffi:
  - `metrics/file.rs`;
  - `session.rs:1004`, the `/dev/fd/N` copy. On Windows, copy from the checked handle with `io::copy`.
  - `durable.rs` `rename_exclusive`: add a `#[cfg(windows)]` arm with `MoveFileExW(from, to, MOVEFILE_WRITE_THROUGH)`, without `MOVEFILE_REPLACE_EXISTING`. `ERROR_ALREADY_EXISTS`/`ERROR_FILE_EXISTS` map to `AlreadyExists`.
- vizdaw-app:
  - `co_producer/settings.rs:344` `make_private`;
  - `region_commands.rs:441` `is_application`. On Windows: the extension is `exe`, `bat` or `cmd`, compared case-insensitively.
- vizctl: `launch.rs:145-269` `private_dir`.
- vizdaw-mcp: `app.rs:206-246`, and `lib.rs:1279` `open_screenshot`.
- core-model `Cargo.toml` and the others: add `core-fsafe`, and drop `libc` where nothing else uses it.

**Interfaces:**
- Consumes: everything Task 2 produces.

- [ ] **Step 1: Write the failing tests.**
  - In `crates/core-ffi/tests/durable_windows.rs`, which runs on all platforms:
    - `save_over_a_file_open_for_reading`: save a project, keep a `File` open on it for reading, and save again. The second save is `Ok` and the file on disk has the new content. If Windows refuses the replace, the save returns an error, the old file is intact, and the new content is kept beside it (today's recovery file).
    - `rename_new_never_replaces`: `rename_new(a, b)` with `b` present gives `AlreadyExists`, and `b` is unchanged.
  - `a_windows_relative_path_is_saved_with_slashes`, in core-ffi's existing project round-trip tests: a media file in `Audio\take 1.wav` relative to the project is written as `Audio/take 1.wav`, and the project reopens with the media found.
- [ ] **Step 2:** Run `cargo test -p core-ffi --test durable_windows`. Expected: the new tests pass on the Mac (they pin today's behaviour); the Windows run comes in Task 8.
- [ ] **Step 3: Replace each listed site** with the `core_fsafe` call. Unix behaviour is unchanged, which the existing Mac and Linux tests prove.
- [ ] **Step 4: Verify.**
  - On the Mac: `cargo test -p core-model -p core-media -p core-ffi -p vizdaw-app -p vizctl -p vizdaw-mcp` passes.
  - On the Linux box: the same command passes.
  - `cargo check --target x86_64-pc-windows-msvc --all-targets` for those crates shows no errors outside core-control and core-host.
- [ ] **Step 5: Commit** with the message `refactor: use core-fsafe for regular opens, private folders and positioned reads; exclusive rename on Windows`.

### Task 4: The control channel on Windows

**Files:**
- Modify: `crates/core-control/Cargo.toml`. Add `core-fsafe`, plus `uds_windows = "1"` under `cfg(windows)`.
- Create: `crates/core-control/src/transport.rs`.
- Modify: `crates/core-control/src/server.rs`, `client.rs`, `lib.rs`.
- Modify: `crates/core-ffi/src/control.rs:2210`, the socket path on Windows.
- Modify: `crates/vizctl/src/cli.rs`, `crates/vizdaw-mcp/src/app.rs`.
- Test: `crates/core-control/tests/server.rs` and `tests/co_producer.rs`; remove their Unix-only gating.

**Interfaces:**
- Produces, in `core_control::transport`:
  - `pub type Listener`: `std::os::unix::net::UnixListener` on Unix, `uds_windows::UnixListener` on Windows.
  - `pub type Stream`: likewise.
  - `pub type RawPeer`: `RawFd` on Unix, `RawSocket` on Windows.
  - Both platforms' types already have `bind`, `accept`, `connect`, `set_nonblocking`, `try_clone`, `set_read_timeout`, `set_write_timeout`, `Read` and `Write`. The server and client use only those.
- `Config.peer: Option<PeerHook>` keeps its shape, with `PeerHook` taking `RawPeer`. On Windows it is always `None` in this step.
- The socket path on Windows: `%LOCALAPPDATA%\VizDAW\control\<role>.sock`. The folder is made with `create_private_dir`. The client finds it by the same rule it uses today: `--control`/`VIZDAW_CONTROL` first, then the default.

- [ ] **Step 1: Write the failing test.** Add `the_control_folder_admits_only_this_user` to `tests/server.rs`: start a server, then `verify_private_dir(socket_dir)` is `Ok`. On Windows, also assert that the socket file's DACL has only `current_user()`'s ACE. Remove `#![cfg(unix)]` from `tests/server.rs` and `tests/co_producer.rs`; tests that use Unix-only APIs get a per-test `cfg_attr(windows, ignore = …)`.
- [ ] **Step 2:** Run `cargo test -p core-control`. Expected: PASS on the Mac before the change. Then switch to `transport::*` with no behaviour change, and it still passes.
- [ ] **Step 3: Implement.**
  - The server's `prepare` and `verify_dir` call `core_fsafe::{create_private_dir, verify_private_dir, file_id}`.
  - The socket-identity check (`is_socket`, plus dev/ino unchanged since bind) uses `file_id`.
  - On Windows the `is_socket` check becomes "`file_id` matches the bound file's".
  - `vizctl` and `vizdaw-mcp` connect through `core_control::client`, whose transport is the same as the server's.
- [ ] **Step 4: Verify.**
  - `cargo test -p core-control -p vizctl -p vizdaw-mcp` passes on the Mac and on the Linux box.
  - `cargo check --target x86_64-pc-windows-msvc --all-targets -p core-control -p vizctl -p vizdaw-mcp` shows no errors.
- [ ] **Step 5: Commit** with the message `feat(core-control): the control socket on Windows (AF_UNIX), private folder via core-fsafe`.

### Task 5: VST3 and CLAP plug-ins on Windows

**Files:**
- Modify: `crates/core-host/src/vst3/ffi.rs:225-275` and `src/vst3/module.rs:103-135`. Add a Windows module path and load step.
- Modify: `crates/core-host/src/scan.rs`, the Windows plug-in folders, and the CLAP host's `clap/handlers.rs` and `clap/instance.rs` (their posix-fd and timer support become `cfg(unix)`).
- Modify: `crates/test-plugins/src/bundle.rs` (`copy_bundle`, `bundle`, `vst3_bundle`, `copy_vst3_bundle`) and `src/vst3_module.rs`. Windows exports `InitDll` and `ExitDll`.
- Test: core-host's existing VST3 and CLAP load tests, now run on Windows.

**Interfaces:**
- Produces, in core-host:
  - `pub fn vst3_arch_folder() -> &'static str`: `"x86_64-win"` on Windows x64, and today's values elsewhere.
  - `pub fn default_plugin_folders(format: Format) -> Vec<PathBuf>`: the Global Constraints' Windows folders, and today's lists elsewhere.

- [ ] **Step 1: Write the failing tests.**
  - `windows_folders_follow_the_specs` (Windows): with `CLAP_PATH=C:\a;C:\b`, the CLAP list is `[C:\a, C:\b, <ProgramFilesCommon>\CLAP, <LocalAppData>\Programs\Common\CLAP]`, in that order. The VST3 list is `[<ProgramFilesCommon>\VST3]`.
  - `a_vst3_bundle_binary_is_found_per_arch`: `binary_path` of a test bundle ends in `Contents/<vst3_arch_folder()>/<Name>.vst3` on Windows, and is unchanged elsewhere.
- [ ] **Step 2:** Run `cargo test -p core-host`. Expected: the new tests fail to compile, because `vst3_arch_folder` and `default_plugin_folders` don't exist yet.
- [ ] **Step 3: Implement.**
  - **Windows load:** `libloading::Library::new(binary)`. Call the optional `InitDll() -> bool` if present (false means the load failed with `"the module entry failed"`), and the optional `ExitDll()` at unload; `GetPluginFactory` is as today.
  - **`test-plugins`:** build its VST3 cdylib into the Windows bundle layout, and export `InitDll`/`ExitDll` under `cfg(windows)`. The CLAP test plug-in is copied as `<name>.clap`.
- [ ] **Step 4: Verify.**
  - `cargo test -p core-host -p test-plugins` passes on the Mac and on the Linux box.
  - `cargo check --target x86_64-pc-windows-msvc --all-targets -p core-host -p test-plugins` shows no errors.
- [ ] **Step 5: Commit** with the message `feat(core-host): load VST3 and CLAP plug-ins on Windows; Windows plug-in folders; Windows test bundles`.

### Task 6: `platform-windows` — the services the shared code calls

**Files:**
- Create: `crates/platform-windows/{Cargo.toml, src/lib.rs, src/trash.rs, src/reveal.rs, src/main_thread.rs}`. It depends on `windows-sys` only.
- Modify: `crates/core-ffi/Cargo.toml`, adding `[target.'cfg(windows)'.dependencies] platform-windows`.
- Modify: `crates/core-ffi/src/lib.rs`, and every `cfg(not(target_os = "macos"))` arm that assumes Linux. The sizing report lists the xdg trash, `xdg-open` reveal and the main-thread check; grep `cfg(not(target_os = "macos"))` in core-ffi and vizdaw-app for the rest. Each becomes `cfg(target_os = "linux")`, plus a `cfg(windows)` arm.

**Interfaces:**
- Produces, in `platform_windows`:
  - `pub fn move_to_trash(path: &Path) -> io::Result<()>`: `SHFileOperationW` with `FO_DELETE | FOF_ALLOWUNDO | FOF_NO_UI`.
  - `pub fn reveal(path: &Path) -> io::Result<()>`: run `explorer.exe /select,"<path>"`.
  - `pub fn mark_main_thread()` and `pub fn is_main_thread() -> bool`: the thread id is recorded once at startup.
- **Audio, MIDI, the microphone permission and the plug-in run-loop poll** stay on core-ffi's existing "other systems" arms. That means no devices, and a status line saying `"audio is not available on Windows yet"`. Check that each such arm says so in words; add the message where it is silent.

- [ ] **Step 1: Write the failing tests.**
  - `trash_moves_a_file_out_of_place` (Windows): the file is gone from its folder, and no error.
  - `is_main_thread_is_true_only_on_the_marking_thread`.
  - In core-ffi: `audio_on_windows_says_it_is_not_available` (Windows): opening the engine host live gives that message, not a silent nothing.
- [ ] **Step 2:** Run `cargo test -p platform-windows` on the Windows job or the lab PC. Expected: it fails, because the crate is empty.
- [ ] **Step 3: Implement** the functions above, and switch the Linux-assuming arms.
- [ ] **Step 4: Verify.**
  - `cargo test -p core-ffi -p vizdaw-app` passes on the Mac and on the Linux box; the Linux arms are unchanged in effect.
  - `cargo check --target x86_64-pc-windows-msvc --all-targets -p core-ffi -p vizdaw-app -p vizdaw-play` shows no errors.
- [ ] **Step 5: Commit** with the message `feat(platform-windows): trash, reveal and main-thread services; Linux-only arms say so`.

### Task 6b: Per-user folders on Windows

*(Added during execution, 2026-12-07: the spec's decision 3 had no task.)*

**Files:** the shared code that builds per-user paths from `HOME` with Mac or Linux layouts: `crates/core-host/src/catalog.rs` and `scan.rs`; `crates/core-ffi/src/recovery.rs`, `bundled.rs` and `media.rs`; `crates/vizdaw-app/src/prefs.rs`; and the Co-Producer support folder (vizdaw-app `co_producer/settings.rs`, vizdaw-mcp `app.rs`). Grep for `HOME` in the in-scope crates for any others. `trash_xdg.rs` is Linux-only and stays.

**Interfaces:**
- Produces, in `core_fsafe` (Windows only, next to `local_app_data()`):
  - `pub fn roaming_app_data() -> io::Result<PathBuf>`: `FOLDERID_RoamingAppData`, honouring a `VIZDAW_ROAMING_APP_DATA` override the same way `local_app_data()` honours `VIZDAW_LOCAL_APP_DATA`.
  - `pub fn music_folder() -> io::Result<PathBuf>`: `FOLDERID_Music`, honouring `VIZDAW_MUSIC` the same way.
- On Windows:
  - settings, preferences, catalogs and the Co-Producer support folder are under `roaming_app_data()\VizDAW`;
  - caches, logs, recovery and the plug-in trace are under `local_app_data()\VizDAW`;
  - the user's music or projects folder comes from `music_folder()`.
- Mac and Linux paths are unchanged.
- `vizctl launch --home H` sets `VIZDAW_ROAMING_APP_DATA=H\AppData\Roaming` and `VIZDAW_MUSIC=H\Music` on Windows, beside the local one.

- [ ] **Step 1:** For each site, write a test. On Windows, with the overrides pointing at a temp folder, the path is under the right base. On Mac and Linux, the path is today's.
- [ ] **Step 2:** Add a Windows arm per site. Nothing on Windows may read `HOME`.
- [ ] **Step 3: Verify.**
  - The Mac tests of the touched crates pass.
  - Windows-target clippy is clean for their libs.
  - Mac, Linux and Windows CI pass.
- [ ] **Step 4: Commit** with the message `feat: per-user folders on Windows (roaming settings, local caches, the music folder)`.

### Task 7: The tests run on Windows

**Files:** the 25 test files the sizing spike gated with `#![cfg(unix)]`. Their list is in the sizing report under core-control, core-ffi, core-io, core-model, vizdaw-app, vizdaw-mcp and vizctl.

- [ ] **Step 1: For each file, remove the whole-file gate.** Fix each Unix-only call:
  - **`symlink`:** use a helper `test_symlink(src, dst) -> bool` in each crate's test support. It returns `false`, so the test skips with `eprintln!`, when Windows refuses for lack of privilege.
  - **`from_mode`, `uid`, `mode`:** use `core_fsafe`'s private-folder and private-file functions, or a per-test `cfg_attr(windows, ignore = "<reason>")` when the test is about a Unix permission bit itself.
  - **`UnixStream`:** use `core_control::transport`.
- [ ] **Step 2: Verify.**
  - `cargo test --workspace --exclude platform-macos --exclude platform-linux --exclude vizdaw-gpui --exclude vizdaw-scan --exclude uniffi-bindgen` passes on the Mac and on the Linux box. Nothing that ran before is now skipped there.
  - On Windows, run the same command in CI or on the lab PC, and record every failure.
- [ ] **Step 3: Fix the Windows failures.**
  - Fix each one at its cause.
  - A failure that needs Windows work beyond this step's scope gets an ignore with its reason, plus a gap-table row.
  - Expected classes: `\r\n` in text compares, `\` in paths printed into golden text, files still open at delete or rename, and timing.
- [ ] **Step 4: Commit** with the message `test: the shared crates' tests run on Windows`.

### Task 8: Make the Windows job gating, and write the gap table

**Files:**
- Modify: `.github/workflows/ci.yml`, the `windows` job.
- Create: `docs/windows-gaps.md`
- Modify: `docs/feature-backlog.md`, one row per gap.
- Create: `docs/testing/windows-lab-pc.md`, the lab PC runbook.

- [ ] **Step 1: Make the job gating.** In the `windows` job:
  - drop `continue-on-error`;
  - run `cargo clippy --target x86_64-pc-windows-msvc --all-targets -p <each in-scope crate> -- -D warnings`;
  - then `cargo test` on the same crates.
  - The `rt-check` allocation tests run too if they pass; if not, they get a gap row with the reason.
- [ ] **Step 2: Write `docs/windows-gaps.md`.**
  - It is a table: item, kind (skipped test / not available on Windows yet), reason, and which later step fixes it (approach B, platform-windows audio/MIDI, editors, installer).
  - It lists every `ignore = …` on Windows (`grep -rn 'cfg_attr(windows, ignore' crates`) and every `"not available on Windows yet"` message.
- [ ] **Step 3: Write `docs/testing/windows-lab-pc.md`.** It covers the one-time setup the owner runs as admin:
  - the Rust toolchain, `rustup target` and `x86_64-pc-windows-msvc`;
  - the Visual Studio Build Tools workload `Microsoft.VisualStudio.Workload.VCTools`;
  - OpenSSH Server, and Developer Mode (for symlink tests).
  - It also says where builds go, on the PC's own drive, cleared between slices; how the controller runs the CI commands there over SSH; and that the PC is never a CI runner.
- [ ] **Step 4: Verify.**
  - The slice PR into `next-27.2` shows `windows-latest`, `macos-26`, `ubuntu-latest` and `app (macOS)` all green.
  - The Mac and Linux jobs are unchanged in steps, and none of their tests is newly skipped. Check with `git diff next-27.2-base -- crates/**/tests | grep -c 'cfg_attr(windows'` against the gap table.
- [ ] **Step 5: Commit** with the message `ci: the Windows job gates; docs: Windows gaps and the lab PC runbook`.
