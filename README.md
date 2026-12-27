# VizDAW

VizDAW (pronounced "Vista") is a MIDI-first, open-source digital audio
workstation for macOS, Linux and Windows, inspired by the classic integrated
MIDI-and-audio sequencers of the 1990s.

**Status:** the first release is **27.2.0**: one app, written in Rust with the GPUI
interface toolkit, for macOS, Linux and Windows. It replaces an earlier SwiftUI app
for macOS, which was never released and is now retired. The new app is
being ported from it in stages ("slices").
- The [27.1.0 design](docs/superpowers/specs/2026-11-20-cross-platform-27-1-design.md)
  explains the plan.
- The [parity checklist](docs/superpowers/specs/2026-11-22-parity-checklist.md)
  tracks what has been ported on each platform.

## What works today

- **Projects:** new, open and save, the demo songs, Project Settings, and
  prompts to save on close and quit.
- **The arrangement:** tracks, regions and region waveforms, the track
  list, and undo and redo.
- **MIDI regions:** every note on a MIDI track lives in a named region that
  moves, copies, trims, splits, joins, renames, mutes, loops and deletes
  like an audio region does; audio regions trim at their edges too. A fourth
  tool, Split, cuts audio and MIDI regions, and Edit ▸ Split at Playhead and
  Edit ▸ Join do the same from the menu. Co-Producer reaches all of it
  through its `region.*` commands. Songs saved before 27.2 open with their
  notes grouped into regions by a fixed rule, a new region after four beats
  of silence (not the View ▸ Block Rule setting), and play exactly as before.
- **The transport:** play, loop, locate, markers and locators, the
  transport bar and its fields (a double-click on Tempo or Sig edits it),
  and the click.
- **Editors:** the List editor, the piano roll, the Strip Chart, the drum
  grid and the audio editor, in the bottom pane or (all but the audio
  editor) in windows of their own, with block editing and step entry.
- **Automation:** curved automation (Straight, Hold, Ease In, Ease Out and
  S-Curve segments, with an adjustable bend), automation lanes in the arrange
  window, opened from a track header, with a pencil, arrow and eraser, and a
  tempo lane under the ruler where tempo changes can ramp along a curve.
  Co-Producer can change a curve shape (with your yes), insert a curved tempo
  change, and show or hide the tempo lane and a track's lanes.
- **Recording audio and MIDI:**
  - track inputs and monitoring, and input meters;
  - count-in, pre-roll and punch;
  - loop passes kept as takes, and choosing, renaming and deleting takes;
  - the take drawn as it records.
- **The mixer,** in the Mix view or its own window: channel strips, buses,
  sends, fader groups and VCAs.
- **Plug-ins:** CLAP and VST3 on both platforms, and AU on macOS. Inserts
  are added, moved and bypassed on the strips, plug-ins open their editor
  windows (on Linux under X11 or XWayland), and the Plugin Manager lists
  them. The pickers have a folder per format, and Settings can switch a
  format off.
- **The Media Pool.**
- **Co-Producer,** VizDAW's assistant for agents.
- **Bounce and interchange:**
  - Standard MIDI File import and export;
  - export for another DAW;
  - DAWproject import, export and merge;
  - AAF;
  - Import Stems Folder: a folder of audio stems (WAV, AIFF, CAF, FLAC, M4A or
    MP3) and their MIDI files as a new project. Co-Producer can't run this import itself. Afterwards it can give
    the MIDI tracks software instruments, with your yes.
- **An agent control channel** (`vizctl`) that drives the app for tests and
  automation.
- **Settings:** the Settings window, with its Appearance (six themes:
  Classic Light, Studio Dark, Flat, Console, Symbiotic and EG13), Editing,
  Keys, Audio, Recording, Automation, Surfaces, Plug-ins and Co-Producer
  tabs.
- **Customize Transport Bar** (View menu): drag items onto, along and off the
  bar, size them, and add command buttons.

**Untitled songs** record into `~/Music/VizDAW/Untitled Song <n>` (on Linux
the music folder of your desktop, as set in `~/.config/user-dirs.dirs`). The
folder goes when you save the song elsewhere or close it without saving, unless
you put a file of your own in it.

**Recovered recordings:** if VizDAW quits or crashes while an untitled song is
recording, the next launch moves the takes to the Recovered Recordings folder
and tells you: `~/Library/Application Support/VizDAW/Recovered Recordings`
on macOS, `~/.local/share/vizdaw/Recovered Recordings` on Linux. The message
comes back at each launch until you answer it.

## Not yet in the new app

These worked in the retired Swift app and are still to be ported:

- User themes.

On Linux, live audio goes through PipeWire (0.3.65 or later, opened at run
time: without it the app starts and says "No live audio" in Settings › Audio),
and MIDI through the ALSA sequencer. Linux reads WAV, AIFF, FLAC, MP3, and M4A
(AAC-LC or ALAC) files, and converts sample rates. Live audio without PipeWire
(ALSA directly, or a plain JACK server) is not in 27.2.0.

## Platforms

- **macOS:** 14 or newer, on Arm-based Macs (Apple silicon). Intel Macs are not
  supported at 27.2.0; the package is arm64 only.
- **Linux:** x86_64, with glibc 2.39 or newer (Ubuntu 24.04 or newer), and an
  X11 or Wayland desktop. On Wayland, plug-in editors use
  XWayland. CI builds and tests on Ubuntu. Some editors use an Alt-press drag; if your
  window manager moves windows on Alt-drag, set its drag key to Super in the
  desktop's window settings.

- **Windows:** Windows 11 on x86_64. Live audio goes through WASAPI (shared
  mode) and MIDI through WinMM. Virtual MIDI ports, live MIDI 2.0 and an
  installer are not in 27.2.0; `docs/windows-gaps.md` lists what is left.

## Installing

Packages are made by `scripts/package-release.sh` and attached to the GitHub
release (see `packaging/README.md`).

- **macOS:** unzip `VizDAW-27.2.0.zip` and drag `VizDAW.app` to Applications.
  The package is arm64 only (Apple silicon); Intel Macs can't run it. While
  there is no Developer ID the app is not notarized, so macOS refuses the
  first launch: open System Settings > Privacy & Security, scroll to the
  message about VizDAW and choose Open Anyway.
- **Linux:** install the `.deb` on Ubuntu 24.04 or newer (x86_64):

  ```bash
  sudo apt install ./vizdaw_27.2.0_amd64.deb
  ```

  It brings the Built-in Synth, the default EQ, the menu entry and the MIDI
  file association. `sudo apt remove vizdaw` removes the program; your songs
  and settings stay.
- **Windows:** unzip the `VizDAW` folder anywhere that is not a synced folder
  and run `VizDAW.exe`. It holds the helper programs and the Built-in Synth's
  sounds; `README.txt` inside says where settings (`%APPDATA%\VizDAW`) and
  caches (`%LOCALAPPDATA%\VizDAW`) live. The program is not signed, so
  Windows may warn on the first launch.

## Building from source

You need Rust 1.88 or newer.

**macOS** (with the Xcode Command Line Tools), from the project folder:

```bash
scripts/make-gpui-app.sh release   # builds target/VizDAW-GPUI.app
open target/VizDAW-GPUI.app
```

`scripts/make-gpui-app.sh` with no argument makes a debug build.
`scripts/make-gpui-app.sh package` makes `dist/VizDAW.app`, and
`VIZDAW_NO_BRAND=1 scripts/package-release.sh` zips it for a release (see
`packaging/README.md`: the script needs one of `VIZDAW_NO_BRAND=1` or
`VIZDAW_REQUIRE_BRAND=1`).

**Linux:** first install the libraries the interface needs. On Ubuntu:

```bash
sudo apt-get install libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev \
  libxcb1-dev libvulkan-dev libfontconfig-dev libfreetype-dev
cargo run -p vizdaw-gpui --release
```

Building needs no PipeWire or ALSA headers. For live audio the app opens
`libpipewire-0.3.so.0` (PipeWire 0.3.65 or later) when it runs, and for MIDI
`libasound.so.2`; the PipeWire daemon must be running. Without them the app
still starts, and says why live sound is not there.

On Linux the Built-in Synth and the default EQ are built or fetched first,
into `target/` (the font is about 140 MB; the EQ needs `cmake`, `ninja-build`,
`g++`, `pkg-config` and the JUCE libraries: `libasound2-dev`,
`libfreetype-dev`, `libfontconfig1-dev`, `libx11-dev` and the
`libxcomposite`, `libxcursor`, `libxext`, `libxinerama`, `libxrandr` and
`libxrender` `-dev` packages):

```bash
scripts/fetch-soundfont.sh   # target/soundfont/out/FluidR3_GM.sf2
scripts/build-multiq.sh      # target/multiq/out/Multi-Q.clap
VIZDAW_SOUNDFONT=$PWD/target/soundfont/out/FluidR3_GM.sf2 \
VIZDAW_BUNDLED_PLUGINS=$PWD/target/multiq/out \
cargo run -p vizdaw-gpui --release
```

`VIZDAW_SOUNDFONT` names the font and `VIZDAW_BUNDLED_PLUGINS` the folder of
the default EQ. Without them a Linux build has no Built-in Synth sound (a
bounce says so) and new channels get no EQ.

Run as above to hear the Built-in Synth, live or in a bounce. Setting
`VIZDAW_AUDIO=offline` runs the app on an offline device instead (no sound
card, no MIDI ports): it is for tests, and for a machine with no PipeWire.
Play works there, but offline mode keeps its recording sinks, which never
make the synth, so its bounces are silent.

**Icons:** a plain `cargo build` has the standard icons, which are in this
repo under the MIT licence. Official builds draw three of them, and the
app's icon on macOS, from SymbioticAudio's branded glyphs. Those are all
rights reserved and not in this repo. Forks need do nothing.

- `VIZDAW_BRAND_ICONS`, an absolute path, names a folder with the glyph
  files for `cargo` to build in. Nothing is looked for when it is not set.
  `scripts/brand-icons.sh target/brand-icons` writes the files from a
  symbiotic-design checkout.
- `scripts/make-gpui-app.sh` does both when that checkout is beside this
  folder. `VIZDAW_NO_BRAND=1` makes it build with the standard icons anyway;
  `VIZDAW_REQUIRE_BRAND=1`, for a release, makes it stop without the
  checkout.

**Tests**, on either platform:

```bash
cargo test --workspace
```

The end-to-end tests drive a built app through the control channel; see
`crates/vizctl/tests/e2e_gpui.rs` for how to run them.

[`docs/testing/manual-checks.md`](docs/testing/manual-checks.md) lists the
checks that still need a person. The retired Swift app's sources, and its
notes in [app/README.md](app/README.md), stay in the tree for reference
while the port goes on.

## License

GPL-3.0-only — see [LICENSE](LICENSE). VizDAW bundles Dusk Audio Multi-Q,
which includes parts under the GNU AGPLv3 (JUCE).

VizDAW's own build links SymbioticAudio's branded icons under a GPL section
7 additional permission (see LICENSE). The artwork stays all rights reserved
and is not covered by the GPL.

The standard and angular icons in `crates/vizdaw-app/assets/icons/` are
symbiotic-design's, under the MIT licence.

The release packages carry Dusk Audio Multi-Q (GPL-3.0-or-later), built with JUCE
(AGPLv3) and clap-juce-extensions (MIT), with their licence texts and the
source offer. They also carry the notices of the other third-party code
VizDAW uses, written by `scripts/third-party-notices.sh`. VizDAW > Licences
shows them.

## Disclaimer

VizDAW is an independent project. It is not affiliated with or endorsed by
any other software or hardware company. Any product names it mentions are
trademarks of their respective owners.
