#!/usr/bin/env bash
# Lays out the Windows download: one folder holding the app, its helpers and
# the Built-in Synth's SoundFont with its licence notices.
# Usage: scripts/windows-dist.sh <out-folder>      (for example dist/VizDAW)
#
# It builds nothing. It copies from target/release (the five programs, built
# by `cargo build --release -p vizdaw-gpui -p vizdaw-scan -p vizdaw-mcp
# -p vizctl -p vizdaw-play`) and from target/soundfont/out (scripts/
# fetch-soundfont.sh), and fails naming every file that is missing, before
# it writes anything.
set -euo pipefail

if [[ $# -ne 1 || -z "$1" ]]; then
    echo "usage: scripts/windows-dist.sh <out-folder>" >&2
    exit 2
fi
out="$1"

root="$(cd "$(dirname "$0")/.." && pwd)"
rel="$root/target/release"
font="${VIZDAW_SOUNDFONT_BASE:-$root/target/soundfont}/out"

# "source|destination inside the out folder"
files=(
    "$rel/vizdaw-gpui.exe|VizDAW.exe"
    "$rel/vizdaw-scan.exe|vizdaw-scan.exe"
    "$rel/vizdaw-mcp.exe|vizdaw-mcp.exe"
    "$rel/vizctl.exe|vizctl.exe"
    "$rel/vizdaw-play.exe|vizdaw-play.exe"
    "$font/FluidR3_GM.sf2|sounds/FluidR3_GM.sf2"
    "$font/licences/COPYING.txt|licences/FluidR3_GM-COPYING.txt"
    "$font/licences/SOURCE.txt|licences/FluidR3_GM-SOURCE.txt"
)

missing=()
for entry in "${files[@]}"; do
    [[ -f "${entry%%|*}" ]] || missing+=("${entry%%|*}")
done
if [[ ${#missing[@]} -gt 0 ]]; then
    echo "windows-dist: missing:" >&2
    printf '  %s\n' "${missing[@]}" >&2
    exit 1
fi

rm -rf "$out"
mkdir -p "$out/sounds" "$out/licences"
for entry in "${files[@]}"; do
    cp "${entry%%|*}" "$out/${entry##*|}"
done

cat >"$out/README.txt" <<'TXT'
VizDAW for Windows
==================

To run it: keep this folder together, and open VizDAW.exe. It needs no
installer. Run it from a normal folder on the PC's own drive, not from a
synced or network folder.

What is in the folder
  VizDAW.exe        the app
  vizdaw-scan.exe   the plug-in scanner the app starts (keep it beside the app)
  vizdaw-mcp.exe    the Co-Producer's bridge, started by an AI assistant
  vizctl.exe        a command-line tool that drives a running app
  vizdaw-play.exe   a command-line player: vizdaw-play.exe --list <song>
  sounds\           the Built-in Synth's SoundFont (found beside VizDAW.exe;
                    nothing to set)
  licences\         the SoundFont's licence and where it came from

Where VizDAW keeps things
  Settings and preferences:   %APPDATA%\VizDAW
  Caches (the plug-in list, recovery data, the control folder):
                              %LOCALAPPDATA%\VizDAW
  New songs:                  your Music folder

This is a test build: it is not signed, so Windows may show a warning the
first time. It changes no Windows audio or MIDI setting.
TXT
echo "windows-dist: wrote $out"
