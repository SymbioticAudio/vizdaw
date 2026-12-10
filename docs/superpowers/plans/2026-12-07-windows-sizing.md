# Windows sizing spike (x86_64-pc-windows-msvc, cargo check only)

Result: ALL 15 in-scope crates pass `cargo check -p <crate> --all-targets` after throwaway patches (59 files, +280/-46; see spike.diff). Time ~45 min. No C build script failed in check (no category d hits). No third-party crate refused Windows (no category e hit by check); but see Surprises.

## Caveat: a green check is hollow in places
The tree already has `cfg(not(unix))` / `cfg(not(any(macos,linux)))` degrade arms, so many Windows paths compile into "unsupported" stubs, not Windows code: core-ffi platform.rs/host.rs (no live audio/MIDI/mic permission on Windows: platform::* only defined for macos|linux, host.rs cfg-gates every use), core-ffi editor.rs/durable.rs/retention.rs/rescue.rs (`cfg(not(unix))` arms), core-host run_loop.rs (`cfg(unix)`), vizdaw-play main.rs (explicit "unsupported OS" main; platform deps only for macos/linux). Several `cfg(not(target_os="macos"))` arms silently assume Linux and compile on Windows: core-ffi trash_xdg (XDG Trash, `cfg(unix)` mod, retention.rs 273/279), core-synth dep, vizdaw-app reveal (xdg-open, plugin_manager.rs:50,70,231), prefs.rs:62, lane_inputs.rs:49, plugins.rs:111, session.rs:1842. These need review, not just compiling.

## Per crate error sites (original, before patches)
### core-model
- file.rs:886-889 `open_regular`: unix OpenOptionsExt + libc O_NOFOLLOW|O_NONBLOCK. (b) CreateFile with FILE_FLAG_OPEN_REPARSE_POINT then check reparse attribute / GetFileType==DISK. Spike: flags dropped on windows.
- libc not a windows dep (consequence).
- tests/copies.rs:161 `os::unix::fs::symlink`. (a) windows symlink_file/dir (needs privilege or Developer Mode).
### core-media
- caf.rs:13,385 / decode.rs:19,113 / import.rs:176,182 / mp4_trim.rs:30,206 `FileExt::read_at`. (a) windows `FileExt::seek_read` (moves cursor; fine for pread-style use here). 4 sites.
- import.rs:226-233 and wav.rs:12,181 `open_regular` with libc::O_NONBLOCK. (b) same as core-model (GetFileType / reparse flag). 2 sites.
- overview.rs:61-66 `MetadataExt::mtime/mtime_nsec` (Stamp). (a) `modified()` + duration since epoch. 1 site.
### core-editor, core-engine, core-synth, core-surface: no errors of their own (blocked only by core-model/core-media).
### core-io
- tests only: base.rs:460, dawproject_limits.rs:1301(use symlink), dawproject_merge_base.rs:365,394, zip.rs:536,537: symlink. (a) test-only. 6 sites.
### core-control
- client.rs:7; server.rs:27,28 `os::unix::net::{UnixListener,UnixStream}`; server.rs:215,276,414-459,539-542,812 use them (set_nonblocking/try_clone/timeouts). (b) named pipe (Win32 CreateNamedPipe / tokio-less std wrapper) or AF_UNIX via a crate (uds_windows) - std has no stable UnixStream on Windows. Whole control channel + Co-Producer socket. Spike: stub UnixStream/UnixListener in crates/winshim_unix.rs (all unimplemented!()).
- server.rs:56,457 `std::os::fd::RawFd` PeerHook + AsRawFd (audit token via platform_macos peer). (c) peer identity on Windows = GetNamedPipeClientProcessId / token SID; RawFd -> HANDLE/SOCKET.
- server.rs:184,201,210-214,246-263,282-287,744-800 DirBuilderExt::mode, PermissionsExt::{mode,from_mode}, MetadataExt::{uid,dev,ino}, FileTypeExt::is_socket: private 0700 dir + owner check + socket identity. (b) ACL via SetNamedSecurityInfo/owner SID (GetSecurityInfo), dev/ino -> GetFileInformationByHandle volume serial + file index; is_socket n/a for pipes. ~25 error lines, ~8 logical sites.
- server.rs:799 test symlink (a). tests/server.rs, tests/co_producer.rs: whole files gated `cfg(unix)`.
### core-host
- vst3/ffi.rs:1205 `b.flags & BusFlags_::kDefaultActive` u32 vs i32 (a).
- vst3/ffi.rs:249 `libloading::os::unix::{Library,RTLD_LAZY,RTLD_LOCAL}` + ModuleEntry/ModuleExit (b) LoadLibrary + VST3 `InitDll`/`ExitDll`/`GetPluginFactory`, bundle layout `Contents/x86_64-win/*.vst3`; module path discovery. Spike: `unimplemented!`.
### test-plugins
- vst3_module.rs:772 `kDefaultActive` u32 vs i32 (a). (Also blocked core-host, core-ffi, vizctl, vizdaw-play.)
### core-ffi
- control.rs:19 imports core_control::server (follow-on of core-control).
- metrics/file.rs:12,53,56,69-74,195 DirBuilderExt/MetadataExt::uid/PermissionsExt/OpenOptionsExt::mode (private dir + 0600 file). (b) ACL/owner SID. 1 module.
- session.rs:1004 `os::fd::AsRawFd` + `/dev/fd/N` copy trick (copy through checked descriptor). (b) copy via the open handle (std::io::copy) or CopyFile on handle; loses APFS clone semantic only on Mac so fine.
- bounce.rs:1237, durable.rs:298, media.rs:1099, stand_ins.rs:169,189,211 test symlinks (a).
- trash_xdg.rs:22 `unix::ffi::{OsStrExt,OsStringExt}`, durable.rs:197,217, external.rs:122, media.rs:301,397,1052, rescue.rs:229,387,519, retention.rs:202 MetadataExt/PermissionsExt/OsStrExt uses (all already inside cfg(unix)/macos/linux blocks, my regexp patch only touched imports; they compiled after cfg'ing imports). (b) where they check uid/inode; (c) trash (SHFileOperation/IFileOperation) belongs in platform-windows; retention.rs:279 already has a `not(unix)` arm.
- 13 integration test files gated `cfg(unix)` (aaf, bounce, co_producer_copies, co_producer, control, dawproject_merge, dawproject, for_daw, interchange, media, metrics, record) - ~50 error lines, all symlink / from_mode / uid / ino / UnixStream. (a) test-only / (b) for the permission ones.
- editor.rs:108 `os::fd::RawFd` run-loop poll: already behind cfg(unix); `not(unix)` arm exists at :114.
### vizdaw-app
- co_producer/settings.rs:344 `make_private` (PermissionsExt) (b). region_commands.rs:441 `is_application` exec-bit check (PermissionsExt::mode) (b: Windows = extension .exe/.app n/a). Tests: external_commands.rs, interchange_commands.rs gated.
### vizdaw-mcp
- app.rs:17,206-246,337,378 `MetadataExt::uid/mode`, 256-266 UnixListener+PermissionsExt (tests), 355-367 (tests), lib.rs:1279-1285 `open_screenshot` O_NOFOLLOW|O_NONBLOCK via libc (b), lib.rs:1362-1468 tests (symlink/uid/from_mode). Plus core_control::client (b: socket). tests/server.rs + support/fake_app.rs gated.
### vizctl
- launch.rs:12,145-269 private-dir creation + uid owner checks (b); launch.rs:375-392 tests; cli.rs:6,491 core_control::client (b: socket). tests cli.rs, e2e.rs, e2e_gpui.rs gated. vizctl only pulls platform crates as linux dev-dependency (cfg(target_os="linux")).
### vizdaw-play
- Only blocked by test-plugins. Own code already compiles to the "unsupported OS" main. platform-macos/linux deps are cfg(target_os) so not pulled on Windows. (c) needs a real Windows audio/MIDI backend (WASAPI/WinMM) -> platform-windows.

## Totals by category (distinct logical sites, lib+bin code; tests in brackets)
- (a) trivial: 7 [+ ~35 test symlink/uid/mode sites in 4 crates, 13+ test files gated]. (read_at x4, mtime x1, u32/i32 x2)
- (b) needs Windows equivalent: ~22 [+ test-only]. open_regular x4 (model, media x2, mcp screenshot), private-dir/owner/perm idiom x8 (control server, core-ffi metrics, session /dev/fd, vizctl launch x2, app settings, mcp app.rs, region_commands), dev/ino identity x1, Unix-socket channel x3 (server, client, mcp/vizctl consumers), VST3 module load x1 (+ CLAP/AU unchecked).
- (c) platform-windows service: 5 compile-visible (peer identity RawFd, trash, reveal, mic permission/live HAL/MIDI/rt, main-thread/run loop) - all currently masked by `cfg(not(unix))` or platform::* gating, so only seen by reading cfg.
- (d) build script / C toolchain: 0 (check got through every build script; no linking done).
- (e) third-party crate without Windows support: 0 found by check. libloading::os::unix API is Unix-only (counted b).
- Windows-only warnings: 29 warning lines total in last full run (14 unused/never-used, mostly cfg residue; some from my stubs), not itemised.

## Per crate error counts (first-error views; before patches)
core-model 4 (+1 test); core-media 17; core-io 0 lib (6 test); core-control 21 lib / 32 with tests; core-host 3; test-plugins 1; core-ffi 10 lib + ~50 tests; vizdaw-app 2 lib + 3 tests; vizdaw-mcp 10 lib + ~20 tests; vizctl 14 lib + ~18 tests; vizdaw-play 0 own; core-editor/engine/synth/surface 0 own.

## Surprises
1. Check passes only by degrading: Windows currently compiles into the existing "other systems" stubs (no audio, no MIDI, no mic permission, no run loop, no trash).
2. `cfg(not(target_os="macos"))` arms compile on Windows but assume Linux (xdg trash, xdg-open reveal, core-synth, ModuleEntry VST3).
3. Control channel (Unix socket) is the largest genuine port item; std has no UnixStream on Windows.
4. The whole security idiom (0700/0600, uid==owner, O_NOFOLLOW, dev/ino, /dev/fd) is repeated in ~8 places: one shared helper crate (core-model fs-safety) would collapse (b).
5. Linking/MSVC SDK untested (check only); clack/uniffi etc. could fail at link.

## git diff --stat of throwaway patches
59 files changed, 280 insertions(+), 46 deletions(-) (incl. 2 new untracked files: crates/winshim_unix.rs shim of unix fs/net ext traits and crates/core-media/src/winshim.rs read_at). Full diff: spike.diff.
Patch kinds: cfg-gated imports to shim (14 src files), `#![cfg(unix)]` on 25 test files, windows `symlink_file` sed in tests, 3 real stubs (core-host ffi dlopen unimplemented, session copy, UnixStream/Listener stub).
