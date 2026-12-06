#!/usr/bin/env bash
# Usage: scripts/package-linux.sh [--in-container]
#
# Makes dist/linux/vizdaw_<version>_amd64.deb from a release build, and leaves
# the package's tree in dist/linux/root/ (usr/ and DEBIAN/). Linux, x86_64,
# in a git checkout of the repository (the commit is the source the package
# names, and its date every file's).
#
# --in-container: the same, run inside the image of packaging/linux/Containerfile
# (Ubuntu 24.04, glibc 2.39) with podman, else docker: the released package
# is built there, so it installs on 24.04 and later whatever the host is. The
# repository is mounted; the build keeps its own cargo target, Multi-Q build
# and sound font under target/release-container/, apart from the host's.
# VIZDAW_CONTAINER_ENGINE=podman or docker picks one (the release workflow
# uses docker).
#
# The brand: as scripts/make-gpui-app.sh (scripts/brand-env.sh). With the
# owner's symbiotic-design checkout (VIZDAW_BRAND_SOURCE, or beside this repo)
# the app has its glyphs and the menu its icon, pictures drawn from
# glyph-39 (never the glyph's SVG). VIZDAW_NO_BRAND=1: the standard icons.
# VIZDAW_REQUIRE_BRAND=1 (the official package): no checkout, no build. In
# the container the checkout is mounted read-only at /brand.
#
# The package has no maintainer scripts: dpkg's triggers refresh the menu,
# MIME and icon caches, so installing, upgrading or removing it touches
# nothing in a home (~/.local/share/vizdaw, ~/.config/vizdaw, ~/Music/VizDAW).
set -euo pipefail
# The newest glibc the package may need: Ubuntu 24.04's, the image's.
GLIBC_CEILING=2.39
root="$(cd "$(dirname "$0")/.." && pwd -P)"
cd "$root"

die() { echo "package-linux: $1" >&2; exit "${2:-1}"; }
usage() { echo "usage: scripts/package-linux.sh [--in-container]" >&2; exit 2; }

in_container=0
case "$#:${1:-}" in
    0:) ;;
    1:--in-container) in_container=1 ;;
    *) usage ;;
esac

[[ "$(uname -s)" == Linux ]] || die "the .deb is built on Linux (this is $(uname -s))"
[[ "$(uname -m)" == x86_64 ]] || die "the .deb is amd64 only (this is $(uname -m))"

repo_url="https://github.com/SymbioticAudio/vizdaw"
top="$(git rev-parse --show-toplevel 2>/dev/null || true)"
if [[ -z "$top" ]] || [[ "$(cd "$top" && pwd -P)" != "$root" ]] || ! git rev-parse -q --verify 'HEAD^{commit}' >/dev/null; then
    die "$root is not a git checkout: the package names its commit. Clone the repository ($repo_url) and run it there."
fi

# The version comes from one place: [workspace.package] in the root Cargo.toml.
version="$(awk '/^\[/{s=($0=="[workspace.package]")} s&&/^version[[:space:]]*=/{gsub(/.*=[[:space:]]*"|".*/,"");print;exit}' Cargo.toml)"
[[ -n "$version" ]] || die "no version in Cargo.toml [workspace.package]"

# Before the first cargo build (or the image), which reads VIZDAW_BRAND_ICONS:
# a refused setting or a missing required checkout stops here.
source scripts/brand-env.sh

# ---------------------------------------------------------------------------
# --in-container: build the image, then run this script in it.
if ((in_container)); then
    case "${VIZDAW_CONTAINER_ENGINE:-}" in
        podman|docker) engine="$VIZDAW_CONTAINER_ENGINE" ;;
        "") if command -v podman >/dev/null; then engine=podman; else engine=docker; fi ;;
        *) die "VIZDAW_CONTAINER_ENGINE must be podman or docker (it is \"$VIZDAW_CONTAINER_ENGINE\")" 2 ;;
    esac
    command -v "$engine" >/dev/null || die "--in-container needs ${VIZDAW_CONTAINER_ENGINE:-podman or docker}"
    image="vizdaw-deb-build:ubuntu-24.04"
    "$engine" build -t "$image" -f packaging/linux/Containerfile packaging/linux

    ct="target/release-container"
    mkdir -p "$ct/cargo-home"
    run=(run --rm --init -v "$root:/src" -w /src
        # The mounts may belong to another uid (docker on a CI host): git
        # refuses those without safe.directory.
        -e GIT_CONFIG_COUNT=2
        -e GIT_CONFIG_KEY_0=safe.directory -e GIT_CONFIG_VALUE_0=/src
        -e GIT_CONFIG_KEY_1=safe.directory -e GIT_CONFIG_VALUE_1=/brand
        -e "CARGO_HOME=/src/$ct/cargo-home"
        -e "CARGO_TARGET_DIR=/src/$ct/cargo"
        -e "VIZDAW_MULTIQ_BASE=/src/$ct/multiq"
        -e "VIZDAW_SOUNDFONT_BASE=/src/$ct/soundfont")
    # Files made in the mount belong to the host's user: rootless podman maps
    # the container's root to it; docker (and rootful podman) run as it.
    rootless=false
    [[ "$engine" == podman ]] && rootless="$(podman info --format '{{.Host.Security.Rootless}}')"
    if [[ "$rootless" != true ]]; then
        run+=(--user "$(id -u):$(id -g)" -e HOME=/tmp)
    fi
    for v in VIZDAW_NO_BRAND VIZDAW_REQUIRE_BRAND CARGO_BUILD_JOBS; do
        [[ -z "${!v:-}" ]] || run+=(-e "$v=${!v}")
    done
    if [[ -n "$brand" ]]; then
        source_dir="$(cd "${VIZDAW_BRAND_SOURCE:-$root/../symbiotic-design}" && pwd -P)"
        run+=(-v "$source_dir:/brand:ro" -e VIZDAW_BRAND_SOURCE=/brand)
    fi
    echo "package-linux: $engine ${run[*]} $image scripts/package-linux.sh" >&2
    "$engine" "${run[@]}" "$image" scripts/package-linux.sh
    exit 0
fi

# ---------------------------------------------------------------------------
# The build.
for tool in cargo dpkg-deb dpkg-shlibdeps objdump readelf strings strip python3 md5sum; do
    command -v "$tool" >/dev/null || die "$tool is missing (packaging/linux/build-deps.sh, and dpkg-dev)"
done
if [[ -n "$brand" ]]; then
    command -v rsvg-convert >/dev/null || die "rsvg-convert is missing (librsvg2-bin)"
fi
commit="$(git rev-parse HEAD)"
# A modified work tree says so in the copyright file (an official build is
# refused one by scripts/package-release.sh).
[[ -z "$(git status --porcelain)" ]] || commit="$commit (modified)"
SOURCE_DATE_EPOCH="$(git log -1 --format=%ct HEAD)"
export SOURCE_DATE_EPOCH
tgt="${CARGO_TARGET_DIR:-$root/target}"
multiq="${VIZDAW_MULTIQ_BASE:-$root/target/multiq}/out"
soundfont="${VIZDAW_SOUNDFONT_BASE:-$root/target/soundfont}/out"

# The bundled EQ and the sound font (each script is a no-op when its output
# is up to date), then everything the package needs from them.
scripts/build-multiq.sh || die "scripts/build-multiq.sh failed"
scripts/fetch-soundfont.sh || die "scripts/fetch-soundfont.sh failed"
for f in "$multiq/Multi-Q.clap" "$multiq/licences/AGPL-3.0.txt" "$multiq/licences/SOURCE.txt" \
    "$soundfont/FluidR3_GM.sf2" "$soundfont/licences/COPYING.txt" LICENSE packaging/linux/org.vizdaw.VizDAW.desktop \
    packaging/linux/org.vizdaw.VizDAW.xml; do
    [[ -f "$f" ]] || die "$f is missing"
done

# The notices read the crates' sources offline, so they are fetched first.
cargo fetch --locked
notices="$tgt/third-party/THIRD-PARTY.txt"
VIZDAW_REQUIRE_SOUNDFONT=1 scripts/third-party-notices.sh --target x86_64-unknown-linux-gnu "$notices"
[[ -s "$notices" ]] || die "$notices is missing"

# Without the screenshot feature: on Linux ui.screenshot reads the window
# from the X server (H6 Ruling 3).
cargo build --release --locked -p vizdaw-gpui -p vizdaw-scan -p vizdaw-mcp

dist="dist/linux"
tree="$dist/root"
rm -rf "$dist"
mkdir -p "$tree/DEBIAN" "$tree/usr/bin" "$tree/usr/lib/vizdaw/plugins" "$tree/usr/share/vizdaw/sounds" \
    "$tree/usr/share/vizdaw/Licences" "$tree/usr/share/applications" "$tree/usr/share/mime/packages" \
    "$tree/usr/share/doc/vizdaw"
programs=(vizdaw-gpui vizdaw-scan vizdaw-mcp)
for p in "${programs[@]}"; do
    strip --strip-unneeded -o "$tree/usr/bin/$p" "$tgt/release/$p"
done
cp "$multiq/Multi-Q.clap" "$tree/usr/lib/vizdaw/plugins/Multi-Q.clap"
cp "$soundfont/FluidR3_GM.sf2" "$tree/usr/share/vizdaw/sounds/FluidR3_GM.sf2"
licences="$tree/usr/share/vizdaw/Licences"
cp LICENSE "$licences/LICENSE"
cp "$notices" "$licences/THIRD-PARTY.txt"
cp -R "$multiq/licences" "$licences/Multi-Q"
diff -r "$multiq/licences" "$licences/Multi-Q" >/dev/null || die "Multi-Q's licences were not copied whole"
cp packaging/linux/org.vizdaw.VizDAW.desktop "$tree/usr/share/applications/"
cp packaging/linux/org.vizdaw.VizDAW.xml "$tree/usr/share/mime/packages/"

elfs=("${programs[@]/#/$tree/usr/bin/}" "$tree/usr/lib/vizdaw/plugins/Multi-Q.clap")

# The menu's icon: glyph-39 drawn as the Mac's (black on a gold rounded tile),
# as pictures. The glyph's SVG and the drawing made from it stay in a
# temporary folder, never in the tree.
if [[ -n "$brand" ]]; then
    work="$(mktemp -d)"
    trap 'rm -rf "$work"' EXIT
    python3 -I - "$brand/glyph-39.svg" "$work/icon.svg" <<'PY'
import re, sys
glyph = open(sys.argv[1], encoding="utf-8").read()
glyph = re.sub(r"<\?xml[^>]*\?>", "", glyph).strip()
glyph = glyph.replace("currentColor", "#000000").replace('stroke-width="1.2"', 'stroke-width="1.6"')
# The glyph spans ~20/24 of its box; it fills ~68% of the 824-unit tile.
size = 824 * 0.82
at = 512 - size / 2
head = re.match(r"<svg\b[^>]*>", glyph)
if not head:
    sys.exit("package-linux: glyph-39.svg has no <svg> element")
tag = re.sub(r'\s(width|height|x|y)="[^"]*"', "", head.group(0))
tag = tag[:-1] + f' x="{at:.2f}" y="{at:.2f}" width="{size:.2f}" height="{size:.2f}">'
glyph = tag + glyph[head.end():]
open(sys.argv[2], "w", encoding="utf-8").write(
    '<svg xmlns="http://www.w3.org/2000/svg" width="1024" height="1024" viewBox="0 0 1024 1024">\n'
    '<defs><linearGradient id="tile" x1="0" y1="0" x2="0" y2="1">'
    '<stop offset="0" stop-color="#f4c844"/><stop offset="1" stop-color="#eab828"/>'
    "</linearGradient></defs>\n"
    '<rect x="100" y="100" width="824" height="824" rx="185" ry="185" fill="url(#tile)"/>\n'
    + glyph + "\n</svg>\n")
PY
    for n in 48 128 256 512; do
        dir="$tree/usr/share/icons/hicolor/${n}x${n}/apps"
        mkdir -p "$dir"
        rsvg-convert -w "$n" -h "$n" -o "$dir/org.vizdaw.VizDAW.png" "$work/icon.svg"
    done
fi

# ELF checks. No packaged program or plug-in may need a glibc newer than the
# fixed ceiling (not this machine's: a host build must not raise it).
scripts/check-glibc.sh "$GLIBC_CEILING" "${elfs[@]}" || die "a program needs a newer glibc than $GLIBC_CEILING (build it --in-container)"

# What the programs link: dpkg-shlibdeps, in a folder of its own with the
# stub control file it reads.
shlib_dir="$(mktemp -d)"
mkdir "$shlib_dir/debian"
printf 'Source: vizdaw\n\nPackage: vizdaw\nArchitecture: amd64\n' >"$shlib_dir/debian/control"
abs_elfs=()
for elf in "${elfs[@]}"; do abs_elfs+=("$root/$elf"); done
shlibs="$(cd "$shlib_dir" && dpkg-shlibdeps -O "${abs_elfs[@]}" 2>"$shlib_dir/warnings")" || {
    cat "$shlib_dir/warnings" >&2
    die "dpkg-shlibdeps failed"
}
rm -rf "$shlib_dir"
shlibs="${shlibs#shlibs:Depends=}"
[[ -n "$shlibs" ]] || die "dpkg-shlibdeps found no dependencies"

# What they open at run time (dlopen), which dpkg-shlibdeps can't see. Every
# library name in the ELFs' strings is linked (above), listed here, or
# ignored with its reason; a new one stops the build until it is placed.
declare -A depends_rt=(
    # The renderer (wgpu's Vulkan backend, through ash).
    [libvulkan.so.1]=libvulkan1
    [libvulkan.so]=libvulkan1
    # The keyboard (xkbcommon) under X11 and Wayland.
    [libxkbcommon.so.0]=libxkbcommon0
    [libxkbcommon-x11.so.0]=libxkbcommon-x11-0
    # The Wayland backend (wayland-backend's dlopen feature).
    [libwayland-client.so.0]=libwayland-client0
    [libwayland-client.so]=libwayland-client0
    # The renderer's OpenGL ES fallback, when no Vulkan driver answers
    # (wgpu's GLES backend: EGL, and EGL's Wayland surfaces).
    [libEGL.so.1]=libegl1
    [libEGL.so]=libegl1
    [libwayland-egl.so.1]=libwayland-egl1
    [libwayland-egl.so]=libwayland-egl1
    # MIDI (platform-linux opens the ALSA sequencer).
    [libasound.so.2]="libasound2t64 | libasound2"
    # The bundled EQ's window (JUCE opens the X11 libraries).
    [libX11.so.6]=libx11-6
    [libXext.so.6]=libxext6
    [libXinerama.so.1]=libxinerama1
    [libXrandr.so.2]=libxrandr2
    [libXcursor.so.1]=libxcursor1
    [libXrender.so.1]=libxrender1
    [libXss.so.1]=libxss1
)
declare -A recommends_rt=(
    # Live audio (platform-linux opens PipeWire; the app runs without it).
    [libpipewire-0.3.so.0]="libpipewire-0.3-0t64 | libpipewire-0.3-0"
)
declare -A ignored_rt=(
    [libc.so.6]="glibc, linked"
)
needed=" $(for elf in "${elfs[@]}"; do readelf -d "$elf" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'; done | sort -u | tr '\n' ' ')"
unplaced=()
while IFS= read -r name; do
    [[ -n "$name" ]] || continue
    [[ "$needed" == *" $name "* ]] && continue
    [[ -n "${depends_rt[$name]:-}" || -n "${recommends_rt[$name]:-}" || -n "${ignored_rt[$name]:-}" ]] && continue
    unplaced+=("$name")
done < <(for elf in "${elfs[@]}"; do strings -a "$elf"; done | grep -Eo 'lib[A-Za-z0-9_+-]+\.so(\.[0-9]+)*' | sort -u)
if ((${#unplaced[@]})); then
    die "the programs name libraries no list places: ${unplaced[*]} (add each to depends_rt, recommends_rt or ignored_rt in $0)"
fi

# Depends: the linked libraries, then the opened ones not already there.
depends="$shlibs"
add_dep() {
    local pkg="$1" first="${1%% *}"
    [[ ", $depends," == *", $first "* || ", $depends," == *", $first,"* ]] || depends="$depends, $pkg"
}
for name in $(printf '%s\n' "${!depends_rt[@]}" | sort); do
    add_dep "${depends_rt[$name]}"
done
recommends="mesa-vulkan-drivers | vulkan-icd, pipewire"
for name in $(printf '%s\n' "${!recommends_rt[@]}" | sort); do
    recommends="$recommends, ${recommends_rt[$name]}"
done
recommends="$recommends, xdg-desktop-portal"

# The copyright file: the licence, where the source is, where the notices are.
holder="$(grep -m1 '^Copyright (C) ' LICENSE | sed 's/^Copyright (C) //')"
[[ -n "$holder" ]] || die "LICENSE names no copyright holder"
# The sound font's holder, as its own licence file names it.
sf_holder="$(grep -m1 '^Copyright ' "$soundfont/licences/COPYING.txt" | sed -E 's/^Copyright (\([cC]\) )?//')"
[[ -n "$sf_holder" ]] || die "the sound font's COPYING.txt names no copyright holder"
{
    echo "Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/"
    echo "Upstream-Name: VizDAW"
    echo "Source: $repo_url"
    echo "Comment: This package is built from commit $commit of $repo_url."
    echo " The notices of the third-party code it carries are in /usr/share/vizdaw/Licences:"
    echo " THIRD-PARTY.txt (the Rust crates, the sound font and the data files) and"
    echo " Multi-Q/ (the bundled Multi-Q EQ, with JUCE under the GNU AGPLv3; its"
    echo " SOURCE.txt says where that source is). VizDAW > Licences shows them too."
    echo
    echo "Files: *"
    echo "Copyright: $holder"
    echo "License: GPL-3.0-only"
    sed -e 's/^$/./' -e 's/^/ /' LICENSE
    echo
    echo "Files: usr/share/vizdaw/sounds/*"
    echo "Copyright: $sf_holder"
    echo "License: MIT"
    echo " The text is in /usr/share/vizdaw/Licences/THIRD-PARTY.txt, under Sounds."
    echo
    echo "Files: usr/lib/vizdaw/plugins/*"
    echo "Copyright: the authors of Multi-Q (see Multi-Q/SOURCE.txt for the source)"
    echo " Raw Material Software Limited (JUCE)"
    echo " 2019-2020, Paul Walker (clap-juce-extensions)"
    echo " 2021 Alexandre Bique (CLAP, clap-helpers)"
    echo " and the holders named in /usr/share/vizdaw/Licences/Multi-Q/JUCE-deps/"
    echo "License: GPL-3.0-or-later and AGPL-3.0-only and MIT"
    echo " Multi-Q is GPL-3.0-or-later: its own licence file is"
    echo " /usr/share/vizdaw/Licences/Multi-Q/Multi-Q-LICENSE."
    echo " JUCE is used under the AGPLv3 only: /usr/share/vizdaw/Licences/Multi-Q/AGPL-3.0.txt"
    echo " and JUCE-LICENSE.md. CLAP and clap-helpers are MIT (CLAP-LICENSE), and"
    echo " clap-juce-extensions is MIT (clap-juce-extensions-LICENSE.md)."
    echo " The code JUCE compiles in keeps its own licences, in"
    echo " /usr/share/vizdaw/Licences/Multi-Q/JUCE-deps/: FLAC and Ogg Vorbis (BSD-style),"
    echo " zlib, the IJG JPEG library, libpng, HarfBuzz (Old MIT) and SheenBidi (Apache-2.0)."
} >"$tree/usr/share/doc/vizdaw/copyright"

installed="$(du -sk --apparent-size "$tree/usr" | cut -f1)"
cat >"$tree/DEBIAN/control" <<EOF
Package: vizdaw
Version: $version
Architecture: amd64
Maintainer: VizDAW project <noreply@vizdaw.invalid>
Installed-Size: $installed
Depends: $depends
Recommends: $recommends
Section: sound
Priority: optional
Homepage: $repo_url
Description: Record, edit and mix MIDI and audio
 VizDAW is a digital audio workstation: it records, edits and mixes MIDI
 and audio, with plug-ins, a built-in General MIDI synth and a bundled EQ.
 Its MCP server, vizdaw-mcp, lets an agent host work in it.
EOF

# Modes and dates: directories and programs 0755, every other file 0644, all
# dated by the commit; md5sums last.
find "$tree" -type d -exec chmod 0755 {} +
find "$tree" -type f -exec chmod 0644 {} +
chmod 0755 "${programs[@]/#/$tree/usr/bin/}"
(cd "$tree" && find usr -type f | LC_ALL=C sort | xargs -d '\n' md5sum) >"$tree/DEBIAN/md5sums"
chmod 0644 "$tree/DEBIAN/md5sums"
find "$tree" -exec touch -h -d "@$SOURCE_DATE_EPOCH" {} +
[[ -z "$(find "$tree" -name '*.svg' -print -quit)" ]] || die "an SVG is in the tree"

deb="$dist/vizdaw_${version}_amd64.deb"
dpkg-deb --build --root-owner-group "$tree" "$deb"
echo "$deb"
