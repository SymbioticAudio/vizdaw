# Windows step 2: the app on Windows, with live audio and MIDI

Status: for the owner's approval (2026-12-09). Branch `win-step2` from `next-27.2`.

## Intent

The owner wants to run their manual test list (`docs/testing/manual-checks.md`)
on the lab PC (Windows 11, onboard audio, SSH from about 2026-12-12). Step 1
made the shared crates build and test on Windows. Step 2 makes the real app,
`vizdaw-gpui`, build, open and play on Windows, so the checks that need sound
and MIDI can be run there too.

## Goals

- `vizdaw-gpui` builds, passes clippy (`-D warnings`) and its tests on the
  `windows-latest` CI job, and CI keeps the built program as a download for the
  owner to copy to the lab PC.
- On Windows the app opens, makes, edits, saves and reopens songs; imports and
  exports; bounces.
- Live audio out and in through WASAPI: the device lists in Settings › Audio,
  the default device followed when it changes, device loss handled as on the
  other systems, buffer size, input channels, recording.
- Live MIDI in and out through the Windows MIDI API every Windows build has
  (WinMM): source and destination lists, hot-plug, control surfaces on real
  ports, the Built-in Synth and external MIDI destinations.
- Plug-in editor windows for both plug-in formats (owner, 2026-12-09).
- Windows file names that Windows refuses (reserved names such as `CON` and
  `NUL`, trailing dots and spaces) are made safe wherever VizDAW names a file
  (gaps doc row, "must fix before Windows ships").
- The gap rows tagged *Approach B* and *Audio/MIDI* in `docs/windows-gaps.md`
  and *Editors* are done, each with its test, or moved to a later step with a reason.
- A Windows column in the manual checks: which checks apply on Windows.

## Non-goals

- The installer, code signing and auto-update (*Installer* rows).
- ASIO (its SDK licence) and WASAPI exclusive mode; shared mode only.
- Virtual MIDI ports ("VizDAW Out", the control surfaces' own ports) and live
  MIDI 2.0: both need Windows MIDI Services, which goes with the MIDI-CI work.
  Until then those features say they are not available on Windows.
- The 46 *Tests (with approach B)* twin rows, unless a step-2 task touches
  the same test anyway. They change no product code and can be a side slice.
- Hosted CI cannot play sound or MIDI: live audio and MIDI are proven on the
  lab PC by hand, and in CI with fakes.

## Anti-goals

- Changing the lab PC's audio or MIDI settings, or using it as a CI runner.
- Code that changes the Mac or Linux behaviour (their CI stays green and
  unchanged).

## Constraints

- No vendor, DAW or brand names in repo or UI text (licence notices exempt).
- `windows` 0.62 (already in `Cargo.lock` through GPUI) for WASAPI and WinMM:
  no new audio or MIDI crate family.
- Real-time rules as on the other systems: no allocation or locking on the
  render thread; the `rt-check` tests run on Windows.
- The runbook (`docs/testing/windows-lab-pc.md`) has no IP and no user name.

## Approaches

The owner chose B on 2026-12-09:

- **A. Launch first, sound second.** Step 2a: the app opens without live sound;
  2b: audio and MIDI. Something on the lab PC sooner, in smaller steps.
- **B. All at once (chosen).** Launch, audio and MIDI in one step, so the
  first build on the lab PC can run most of the list.

## How (decided)

- **Platform crate:** `platform-windows` gains the modules the other two have,
  with the same names and functions, so `core-ffi/src/platform.rs` aliases it
  the same way: `hal` (a WASAPI backend shaped like the PipeWire one: a
  render loop behind the testable `Render` seam, device lists, default-device
  and device-lost events through `IMMNotificationClient`), `midi` (WinMM),
  `permission` (the Windows microphone privacy setting), `rt` (MMCSS),
  `sinks`. `core-ffi`'s `cfg(any(macos, linux))` arms widen to Windows; its
  "not available on Windows yet" answers go away.
- **Clock:** `now_ns` from QueryPerformanceCounter.
- **App:** `mark_main_thread()` at the start of `run()`; a startup check that
  the Known Folders exist, with a message rather than a panic; Windows fonts
  for the mono and interface faces; the program's icon and manifest; GPUI's
  own Windows file dialogs.
- **CI:** the Windows job builds, clippies and tests `vizdaw-gpui` and
  `vizdaw-scan`, and uploads the release program as an artifact.

## Calls made by the controller (check these)

- **Built-in Synth:** `core-synth` with the same SoundFont as Linux, not the
  system's General MIDI output, so it sounds the same on both. The CI download
  carries the SoundFont beside the program with its licence notice, and the app
  looks for it there (as well as `VIZDAW_SOUNDFONT`).
- **Sample rate:** in shared mode Windows sets the device's rate and VizDAW
  never changes it. The stream asks Windows to convert (`AUTOCONVERTPCM`
  with the default quality), as PipeWire converts on Linux. The song keeps its
  own rate.
- **Reserved names:** mapped on Windows only, in the shared file-name cleaners,
  for every file VizDAW names. A song made elsewhere that refers to such a
  name opens with that media offline, and the existing relink flow finds it.
  Mac and Linux behaviour does not change.
- **Bundled-EQ install folder** (`install_multiq` rows): moved to the
  installer step; it needs the Windows plug-in folder the installer owns.
- **Control surfaces:** WinMM shortens port names to 31 characters and numbers
  duplicates. Port matching strips the number prefix and compares the
  shortened name; surfaces that need VizDAW's own virtual ports say they are
  not available on Windows. The runbook asks for the real port names on the
  lab PC, to fix the matching if needed.

## Owner answers (2026-12-09)

- **Plug-in editor windows are in step 2.** Both plug-in formats open their
  editors on Windows in a Win32 parent window, with a timer-driven run loop in
  place of the Unix one, so checks L9–L17, M17, M58 and M59 can be run there.
  The *Editors* gap rows are done in this step.
- **Hardware:** the owner will move some of their rig to the lab PC (which
  devices, to be confirmed about 2026-12-12). The runbook lists what each
  hardware check needs, so the owner can pick what to plug in.

## Left to the builder

Task order and size; the WASAPI stream details (event-driven, buffer sizes
offered); how device names are shown; which manual checks get a Windows
column note.
