#!/usr/bin/env bash
# Fetches the General MIDI SoundFont the Built-in Synth plays into
# target/soundfont/out, with its licence text and SOURCE.txt (host track H5).
# Usage: scripts/fetch-soundfont.sh   (no arguments; macOS and Linux)
# VIZDAW_SOUNDFONT_BASE replaces target/soundfont (scripts/package-linux.sh
# --in-container keeps its own; scripts/third-party-notices.sh reads the same).
#
# The archive is Debian's pristine upstream tarball, checked against ARCHIVE_SHA256
# before anything is unpacked. Only the GM font and the licence file are kept.
# Nothing is installed anywhere outside target/soundfont.
set -euo pipefail

# The pins (Debian's fluid-soundfont_3.1-6.dsc, read 2026-12-03).
ARCHIVE=fluid-soundfont_3.1.orig.tar.gz
ARCHIVE_SIZE=134835922
ARCHIVE_SHA256=2621acaa1c78e4abdb24bdd163230cc577e61276936d6aa6e3180582142f0343
# The SF2 inside the archive, pinned by hand after the first verified
# extraction. The script never edits itself.
SF2_SHA256=74594e8f4250680adf590507a306655a299935343583256f3b722c48a1bc1cb0
INNER=fluid-soundfont-3.1
URLS=(
    "https://deb.debian.org/debian/pool/main/f/fluid-soundfont/$ARCHIVE"
    "https://snapshot.debian.org/archive/debian/20181111T000000Z/pool/main/f/fluid-soundfont/$ARCHIVE"
)

root="$(cd "$(dirname "$0")/.." && pwd)"
base="${VIZDAW_SOUNDFONT_BASE:-$root/target/soundfont}"
out="$base/out"
archive="$base/$ARCHIVE"

# LICENCES is bumped whenever the set of files in out/licences changes.
pins="ARCHIVE_SHA256=$ARCHIVE_SHA256
SF2_SHA256=$SF2_SHA256
LICENCES=1"

# A cargo build finds the font only through VIZDAW_SOUNDFONT (an install
# keeps it under share/vizdaw/sounds): say how.
use_it() {
    echo "soundfont: to play it from a cargo build:"
    echo "export VIZDAW_SOUNDFONT=$out/FluidR3_GM.sf2"
}

if [[ -f "$out/stamp" && "$(cat "$out/stamp")" == "$pins" ]]; then
    echo "soundfont: up to date"
    use_it
    exit 0
fi

# Prints the SHA-256 of a file.
sha256() {
    if command -v sha256sum >/dev/null; then
        sha256sum "$1" | cut -d' ' -f1
    elif command -v shasum >/dev/null; then
        shasum -a 256 "$1" | cut -d' ' -f1
    else
        echo "soundfont: neither sha256sum nor shasum is available" >&2
        exit 1
    fi
}

for tool in curl tar; do
    command -v "$tool" >/dev/null || { echo "soundfont: $tool is missing" >&2; exit 1; }
done

mkdir -p "$base"
if [[ ! -f "$archive" || "$(sha256 "$archive")" != "$ARCHIVE_SHA256" ]]; then
    rm -f "$archive" "$archive.part"
    ok=0
    for url in "${URLS[@]}"; do
        if curl -fsSL -A curl --retry 2 "$url" -o "$archive.part" \
            && [[ "$(wc -c <"$archive.part" | tr -d ' ')" == "$ARCHIVE_SIZE" ]] \
            && [[ "$(sha256 "$archive.part")" == "$ARCHIVE_SHA256" ]]; then
            ok=1
            break
        fi
        echo "soundfont: $url did not give the pinned archive" >&2
        rm -f "$archive.part"
    done
    if [[ $ok != 1 ]]; then
        echo "soundfont: no source matches ARCHIVE_SHA256" >&2
        exit 1
    fi
    mv "$archive.part" "$archive"
fi

work="$base/work"
rm -rf "$work" "$out"
mkdir -p "$work"
tar -xzf "$archive" -C "$work" "$INNER/FluidR3_GM.sf2" "$INNER/COPYING"
sf2="$work/$INNER/FluidR3_GM.sf2"
if [[ "$(sha256 "$sf2")" != "$SF2_SHA256" ]]; then
    rm -rf "$work"
    echo "soundfont: FluidR3_GM.sf2 does not match SF2_SHA256" >&2
    exit 1
fi
if ! grep -q "Permission is hereby granted, free of charge" "$work/$INNER/COPYING"; then
    rm -rf "$work"
    echo "soundfont: COPYING is not the MIT text" >&2
    exit 1
fi

mkdir -p "$out/licences"
cp "$sf2" "$out/FluidR3_GM.sf2"
chmod 644 "$out/FluidR3_GM.sf2"
cp "$work/$INNER/COPYING" "$out/licences/COPYING.txt"
rm -rf "$work"

cat >"$out/licences/SOURCE.txt" <<TXT
FluidR3_GM.sf2, fetched by VizDAW's scripts/fetch-soundfont.sh from:

${URLS[0]}
(else the same file from ${URLS[1]})

Archive   $ARCHIVE, $ARCHIVE_SIZE bytes
          SHA-256 $ARCHIVE_SHA256
SoundFont $INNER/FluidR3_GM.sf2, unchanged
          SHA-256 $SF2_SHA256

Fluid (R3) SoundFont, Copyright (c) 2000-2002, 2008 Frank Wen, released under
the MIT licence. Its text is COPYING.txt, taken unchanged from the archive.
The archive's README also thanks the people who contributed samples.
TXT

# Written last, so a failed fetch is retried on the next run.
printf '%s\n' "$pins" >"$out/stamp"
echo "soundfont: fetched $out"
use_it
