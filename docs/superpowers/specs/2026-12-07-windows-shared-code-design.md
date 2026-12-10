# Windows, step 1: the shared code builds and tests on Windows

Date: 2026-12-07. Status: **approved by the owner, 2026-12-07.** Target: **27.2**, on the `next-27.2` branch (see below).
Parent: `2026-11-20-cross-platform-27-1-design.md` (Windows follows Mac and Linux on the same interface).

## Intent

The owner has a Windows PC in the lab (Lenovo M720t: i5-9600, 40 GB RAM, 256 GB SSD). Windows ships after 27.1, and **a running Windows app isn't needed for a while** (owner, 2026-12-07). What is wanted now is that the **shared code builds and its tests pass on Windows, and stays that way** while 27.1 is finished on Mac and Linux. Then the later Windows app (audio, MIDI, interface, installer) starts from code that is known to be portable, not from months of drift.

## Where the work lands

**(owner, 2026-12-07: "on a new branch or targeted for 27.2")** This work and the MIDI 2.0 work are for **27.2**. They are made on a long-lived branch, `next-27.2`, cut from `next`. Slice PRs target `next-27.2`, so 27.1's `next` and `main` are untouched. `next` is merged forward into `next-27.2` at each 27.1 merge, so the Windows job sees 27.1's changes as they come. After 27.1.0 ships, `next-27.2` becomes `next`. (Branch flow: controller's call.)

## Goals

1. Every **platform-neutral crate** in the workspace builds for `x86_64-pc-windows-msvc`, passes `cargo clippy -D warnings`, and passes its tests on Windows.
2. A **Windows job in CI** (GitHub-hosted `windows-latest`) runs those builds and tests on every PR to `next-27.2`, alongside the Mac and Linux jobs. Once it is first green, it gates merges like the others.
3. The **lab PC** reproduces the CI job, so Windows failures can be debugged by hand.
4. Every test that can't run on Windows yet is skipped **by name**, with its reason and a backlog row. No crate's tests are skipped wholesale.

## Non-goals (later steps)

- A running app: no GPUI interface on Windows (`vizdaw-gpui`), no `platform-windows` crate, no WASAPI/ASIO audio, no Windows MIDI, no plug-in editor windows, no installer or signing.
- Approach B (a `platform-windows` skeleton so the interface compiles) is the natural next step after this one. It's not part of this one.
- Windows on ARM, 32-bit Windows, the GNU toolchain.

## Anti-goals (would make this a failure even if CI is green)

- **Mac or Linux behaviour changes.** Portability fixes keep Mac and Linux doing exactly what they do now; their existing tests prove it.
- **Fake stubs that pretend to work.** A Windows code path either works and is tested, or returns a clear "not available on Windows yet" error and is listed in the gap table. It never silently does nothing.
- **Slowing the Mac and Linux jobs,** or loosening any CI security setting (the fork-PR approval stays as it is).
- **Weakening the control channel's safety on Windows:** only the user who started VizDAW may connect to it, as on Mac and Linux.

## What's in scope

**Included** (from the workspace's dependency graph): `core-model`, `core-editor`, `core-media`, `core-engine`, `core-io`, `core-synth`, `core-surface`, `core-control`, `core-host`, `core-ffi`, `vizdaw-app` (the interface's logic, no GPUI), `vizdaw-mcp`, `vizctl`, `vizdaw-play`, `test-plugins`.

**Excluded:** `platform-macos`, `platform-linux`, `vizdaw-gpui`, `vizdaw-scan`, `uniffi-bindgen` (Swift-era tooling).

## Known portability work (found by reading, not yet by building)

- **Control channel** (`core-control` server and client): a Unix socket, guarded by the folder's owner and the socket's user ID.
- **Unix-only code** (`std::os::unix`, `libc`) in about 20 files, including:
  - `core-ffi`: durable saves, media, editors, stand-ins, external files, retention, metrics, clock, rescue, bounce and the Linux trash;
  - `core-host`: its run loop, scan, the VST3 and CLAP hosts;
  - `core-media`'s export.
- **Hard-coded Unix assumptions:** per-user folders follow the XDG rules on Linux; there is file locking and signal handling, and paths are joined with `/`.
- **Plug-in bundles:** VST3 and CLAP plug-ins are DLLs on Windows. The test plug-ins and the scanner must build and find the Windows layout, for example `X.vst3/Contents/x86_64-win/X.vst3`.
- **Test data:** test files must check out byte-for-byte the same on Windows. Git's line-ending conversion must not touch them.

## Approaches considered

- **A. The shared crates build and test on Windows, guarded by CI. Chosen by the owner, 2026-12-07.** This is exactly "the shared code first", and CI stops it drifting.
- **B. A, plus a skeleton `platform-windows` crate so the GPUI interface compiles.** It catches interface problems early, but it keeps stubs alive that nobody uses for a while. It is the next step, not this one.
- **C. Cross-compile from the Mac only.** It's cheap, but it can't run the tests and misses runtime differences such as paths and file locking.

## Decisions

Decided by the owner:

- Approach A.
- No running build is needed for now.

The rest are my calls, which the owner can correct:

1. **Toolchain:** MSVC (`x86_64-pc-windows-msvc`), the standard one for Windows audio software and for the VST3 SDK.
2. **The control channel on Windows:** an **AF_UNIX socket**, as on Mac and Linux (Windows 10 1803 and later have them), in a private folder under `%LOCALAPPDATA%\VizDAW`. *(Revised during planning, 2026-12-07, controller's call: the first draft said a named pipe. The sizing run showed the server and client lean on socket timeouts, `try_clone` and non-blocking accept; AF_UNIX keeps one code path where a pipe would need a second one built on overlapped I/O.)*
   - It must refuse other users: the folder's access list is protected and grants only the current user's SID, so no one else can reach the socket file. `verify_private_dir` refuses a folder with any other entry.
   - Clients (`vizctl`, `vizdaw-mcp`) find the socket by the same rules as today.
   - "Another user is refused" is tested by checking the folder's and the socket file's access lists, which needs no second account on the runner.
3. **Per-user folders:**
   - settings and catalogs go in `%APPDATA%\VizDAW`;
   - caches, logs and the plug-in trace go in `%LOCALAPPDATA%\VizDAW`.
   - They're found through the Known Folders API, never by building paths by hand.
4. **Platform services the shared code calls** (trash, reveal in the file manager, the microphone permission, the main-thread check, the run-loop poll):
   - They live in a **new, small `platform-windows` crate**, wired in through `[target.'cfg(windows)'.dependencies]` the same way `core-ffi` and `vizdaw-play` pull in `platform-macos` and `platform-linux`. In this step it holds **only these services**; audio, MIDI and windows come later (approach B and after).
   - A Windows version is written now if it's small, roughly 50 lines with `windows-sys`.
   - Otherwise it returns a clear "not available on Windows yet" error, and the gap table lists it.
   - `core-ffi` builds with its **whole API** on Windows, the one `vizdaw-app` uses; only code that is Linux- or Mac-specific already, such as the Linux trash, stays behind its existing `cfg`. Its `uniffi` dependency stays as it is.
5. **Plug-in folders on Windows:** as the VST3 and CLAP specifications give them: `%COMMONPROGRAMFILES%\VST3`, `%COMMONPROGRAMFILES%\CLAP`, and the user's CLAP folder `%LOCALAPPDATA%\Programs\Common\CLAP`, with `CLAP_PATH` honoured. The base folders come from the Known Folders API; the rest of each path is the specification's.
   - `test-plugins` builds **both its CLAP and its VST3 test plug-ins** as Windows DLLs in the Windows bundle layout.
   - The host tests **load them for real** on Windows: process, parameters, state, all without an interface.
   - Editor windows are not in scope.
6. **The CI job:**
   - Hosted `windows-latest` only. The lab PC is **not** a CI runner: it's for hand debugging, and a self-hosted runner on a public repo is a risk this step doesn't need.
   - It's added at the start of the slice and may be red on that slice's own work-in-progress pushes. The slice's next→main PR merges only when it's green, as with the Mac and Linux jobs. If branch protection lists required checks, it's added there once green.
   - The first task is a **sizing run**: the job runs `cargo check` on the included crates, and the resulting error list sizes and orders the work.
   - It runs `cargo clippy --workspace --exclude …` and `cargo test` on the included crates, with dependency caching.
   - `cargo fmt --check` stays on the Linux job only, since formatting doesn't depend on the platform.
   - The real-time allocation tests (`rt-check`) run on Windows if their allocator hook works there. Otherwise the gap table gets a row.
7. **Line endings:** a `.gitattributes` keeps test data and fixtures binary or LF, so a checkout on Windows matches.
8. **The lab PC:**
   - Builds go to a target folder on its own drive, cleared between slices; with 256 GB the PC fills up fast.
   - I reach it over SSH, the same way as the Linux box, using its own user. I never ask for passwords.
9. **Done means:**
   - the Windows job is green on a PR to main;
   - the Mac and Linux jobs are still green, with no test changed to make them pass;
   - the gap table, in this spec's plan, lists every test skipped on Windows and every "not available on Windows yet" service.

## Left to the builder

- The order of crates; working from the bottom of the dependency graph up is the obvious one, adjusted by the sizing run.
- Whether vendored or third-party crates (for example `vendor/rustysynth`) need fixes; the sizing run will show it. The workspace's minimum Rust version (1.86) stays.
- Which crate provides named pipes. `windows-sys` is preferred, kept small.
- How a test is skipped on Windows. Use `#[cfg_attr(windows, ignore = "reason")]` so the reason shows in the test output.
- The exact CI caching setup.

## Needed from the owner

- The PC's network address and user name.
- Whether it runs Windows 10 or 11.
- OpenSSH Server turned on (Settings → System → Optional features).
- Rust and Visual Studio Build Tools installed. I can give the exact commands; they need admin rights once.
