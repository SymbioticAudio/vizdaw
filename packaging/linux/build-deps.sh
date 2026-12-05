#!/usr/bin/env bash
# The one list of Ubuntu packages a Linux build of VizDAW needs (24.04 and
# later): the interface toolkit's libraries (README), the bundled EQ's
# (scripts/build-multiq.sh, JUCE's list less what its build turns off) and the
# PipeWire and ALSA headers platform-linux's header check reads (nothing links
# them). packaging/linux/Containerfile installs it; so can a person or CI.
# Usage: packaging/linux/build-deps.sh [--print]
#   --print: prints the list, one per line, and installs nothing.
# It runs apt-get as root, or through sudo when it is not root.
set -euo pipefail

packages=(
    # The interface toolkit (README "Linux").
    libxkbcommon-x11-dev libwayland-dev libx11-xcb-dev libxcb1-dev
    libvulkan-dev libfontconfig-dev libfreetype-dev
    # The bundled EQ (scripts/build-multiq.sh).
    cmake ninja-build g++ pkg-config libasound2-dev libfontconfig1-dev
    libx11-dev libxcomposite-dev libxcursor-dev libxext-dev libxinerama-dev
    libxrandr-dev libxrender-dev
    # platform-linux's header check (live audio and MIDI are opened at run time).
    libpipewire-0.3-dev libspa-0.2-dev
)

if [[ "${1:-}" == "--print" ]]; then
    printf '%s\n' "${packages[@]}"
    exit 0
fi
[[ $# -eq 0 ]] || { echo "usage: build-deps.sh [--print]" >&2; exit 2; }

sudo=()
[[ "$(id -u)" == 0 ]] || sudo=(sudo)
export DEBIAN_FRONTEND=noninteractive
"${sudo[@]}" apt-get update
"${sudo[@]}" apt-get install -y --no-install-recommends "${packages[@]}"
