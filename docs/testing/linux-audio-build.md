# Building and testing live audio and MIDI on Linux

How `crates/platform-linux` (host track H3) is built and tested.

## To build or run VizDAW

Nothing new: the packages that `README.md` lists for the interface are
enough. `libpipewire-0.3.so.0` and `libasound.so.2` are opened at run time,
through declarations in `pipewire/ffi.rs` and `seq/ffi.rs`. The build needs no
PipeWire or ALSA headers, no bindgen and no `libclang-dev`. The crate also
builds, and its logic is tested, on macOS.

A package of VizDAW has to name the two libraries itself, because a tool that
reads the binary's links doesn't find them.

## To run its tests

On Ubuntu or Debian:

```bash
sudo apt-get install clang pkg-config libpipewire-0.3-dev libspa-0.2-dev \
  libasound2-dev alsa-utils pipewire-bin
```

- **The Linux test machine** (Ubuntu 26.04, PipeWire 1.6.2) has these. For the
  other suites it lacks `ninja-build` and `xvfb`:
  `sudo apt-get install ninja-build xvfb`.
- **CI** (`ubuntu-latest`, Ubuntu 26.04) installs `libpipewire-0.3-dev
  libspa-0.2-dev libasound2-dev pipewire pipewire-bin` in a step of its own.

## The header check

`crates/platform-linux/tests/ffi_headers.rs` writes a C program from our
declarations, compiles it against the installed headers and compares the
sizes, offsets and numbers it prints. A wrong function, callback or method
signature doesn't compile.

```bash
VIZDAW_REQUIRE_LINUX_HEADERS=1 cargo test -p platform-linux
```

- With the variable set (CI and the Linux test machine), a missing `cc`,
  `pkg-config` or header is a failure. Without it the check is skipped. Off
  Linux it is always skipped.
- The test also loads both installed libraries. It connects to nothing.
- Newer headers may have longer event and method tables than ours, and higher
  version numbers. Anything else that differs is a failure.
- **Another PipeWire version's headers** can be checked without installing
  them: set `PKG_CONFIG_PATH` to a folder with a `libpipewire-0.3.pc` whose
  `Cflags` name them. Checked by hand on 2026-12-03: 0.3.65, 1.0.5, 1.6.2.

**Versions:** the code asks for PipeWire 0.3.65 or later (`MIN_VERSION`). The
oldest system that is promised and proved is the one the packages are built
on (host track H6: Ubuntu 24.04, PipeWire 1.0.5), whose container job runs
this check.

## Commands on the Linux test machine

The controller has a script that copies a worktree's files to the machine
(not `.git`, `target/` or scratch), and runs one command in the copy under a
time limit. Nothing is pushed or checked out there, so uncommitted work can be
tested too. The script is not in this repo.

```bash
zsh box.sh <worktree> <seconds> "<command>"
zsh box.sh ~/workspace/vizdaw-host 1500 \
  "VIZDAW_REQUIRE_LINUX_HEADERS=1 cargo test -p platform-linux"
zsh box.sh ~/workspace/vizdaw-host 3000 \
  "cargo clippy --workspace --all-targets -- -D warnings"
```

- The whole line runs in one bash with `pipefail` under one time limit:
  settings in front, pipes and loops work, and the exit code is the command's.
- Look in the output for `… rows, … functions and … table members match`
  (with `-- --nocapture`): the header check ran and was not skipped.
- Exit 124 is the time limit: a hang to diagnose, never a pass.
- Exit 3 is too little free disk: nothing ran. "No space left on device" is no
  result either. Run again when there is space.
- Two runs a few seconds apart can test the older sources (seen once, cause not
  found). When the sources changed on purpose to see a test fail, put
  `cargo clean -p platform-linux;` in front and look for "Compiling".
- Build and read only. No test changes the desktop session's PipeWire or
  WirePlumber, its default device or a volume, and nothing plays on a real
  device but the manual checks.
