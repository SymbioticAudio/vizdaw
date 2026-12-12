#!/usr/bin/env bash
# Usage: scripts/make-gpui-app.sh [debug|release|package]
#
# debug, release: target/VizDAW-GPUI.app, a minimal dev wrapper around the
# GPUI app's binary. A shell-launched macOS binary cannot take focus; one
# inside an .app can. Signed ad hoc, not for release. `vizctl launch --app
# target/VizDAW-GPUI.app` finds the binary through CFBundleExecutable.
#
# package: dist/VizDAW.app from a release build, for macOS 14 and later, for
# the host's architecture only (arm64 on the Mac mini; no Intel build at
# 27.2.0). Bundle id org.vizdaw.VizDAW, the version from the workspace
# Cargo.toml, built in target/package (its own cargo target dir).
# scripts/package-release.sh then signs (scripts/sign-macos.sh) and zips it.
#
# With a checkout of the owner's symbiotic-design beside this repo (or at
# VIZDAW_BRAND_SOURCE), the app has the owner's brand glyphs and icon; they
# are all rights reserved and never in this repo (scripts/brand-icons.sh).
# Without one it has the standard icons. VIZDAW_NO_BRAND=1: the standard
# icons always. VIZDAW_REQUIRE_BRAND=1 (a release): no checkout, no build.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# Before the first cargo build, which reads VIZDAW_BRAND_ICONS.
source scripts/brand-env.sh

profile="${1:-debug}"
# `screenshot`: ui.screenshot draws the window offscreen (GPUI's
# render_to_image, behind its test-support feature at this pin).
case "$profile" in
    debug)
        app="target/VizDAW-GPUI.app"
        ;;
    release)
        app="target/VizDAW-GPUI.app"
        ;;
    package)
        app="dist/VizDAW.app"
        profile=release
        mode=package
        export MACOSX_DEPLOYMENT_TARGET=14.0
        # Cargo does not fingerprint MACOSX_DEPLOYMENT_TARGET: a package built in
        # target/release could reuse binaries made for a newer macOS. Its own
        # target dir keeps the minos 14.0 binaries apart.
        export CARGO_TARGET_DIR="$root/target/package"
        ;;
    *) echo "usage: make-gpui-app.sh [debug|release|package]" >&2; exit 2 ;;
esac
mode="${mode:-$profile}"
bindir="${CARGO_TARGET_DIR:-target}/$profile"

# The version comes from one place: [workspace.package] in the root Cargo.toml.
version="$(awk '/^\[/{s=($0=="[workspace.package]")} s&&/^version[[:space:]]*=/{gsub(/.*=[[:space:]]*"|".*/,"");print;exit}' Cargo.toml)"
[[ -n "$version" ]] || { echo "make-gpui-app: no version in Cargo.toml [workspace.package]" >&2; exit 1; }
build="$(git rev-list --count HEAD)"
# A package built from a modified work tree says so (an official build is
# refused one by scripts/package-release.sh).
if [[ "$mode" == package && -n "$(git status --porcelain)" ]]; then
    build="$build (modified)"
fi

# The notices run before the app folder is wiped: a failure leaves the last
# good app in place. Build output only, under target/ (it names holders).
if [[ "$mode" != debug ]]; then
    scripts/third-party-notices.sh target/third-party/THIRD-PARTY.txt
fi
# A missing Multi-Q build is made with scripts/build-multiq.sh; if that
# fails, so does this.
multiq="target/multiq/out"
if [[ ! -d "$multiq/Multi-Q.clap" || ! -d "$multiq/Multi-Q.component" || ! -d "$multiq/licences" ]]; then
    echo "make-gpui-app: $multiq is missing; running scripts/build-multiq.sh" >&2
    scripts/build-multiq.sh || { echo "make-gpui-app: scripts/build-multiq.sh failed" >&2; exit 1; }
fi
for f in Multi-Q.clap Multi-Q.component licences; do
    [[ -d "$multiq/$f" ]] || { echo "make-gpui-app: $multiq/$f is missing" >&2; exit 1; }
done

# One command per line: a failure in the first of an && list would not stop
# set -e, and stale binaries in $bindir would be signed and zipped.
case "$profile" in
    debug)
        cargo build -p vizdaw-gpui --features screenshot || exit 1
        cargo build -p vizdaw-scan -p vizdaw-mcp || exit 1
        ;;
    release)
        cargo build -p vizdaw-gpui --release --features screenshot || exit 1
        cargo build -p vizdaw-scan -p vizdaw-mcp --release || exit 1
        ;;
    *) echo "make-gpui-app: no build for profile \"$profile\"" >&2; exit 1 ;;
esac

rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "$bindir/vizdaw-gpui" "$app/Contents/MacOS/vizdaw-gpui"
# The plug-in scanner the catalog runs, next to the app binary
# (vizdaw-app session.rs `live_catalog`).
cp "$bindir/vizdaw-scan" "$app/Contents/MacOS/vizdaw-scan"
# Co-Producer's server, next to the app binary, where Settings ›
# Co-Producer points to it and the app checks its signature
# (vizdaw-gpui co_producer/live.rs `server_path`).
cp "$bindir/vizdaw-mcp" "$app/Contents/MacOS/vizdaw-mcp"
cat > "$app/Contents/Info.plist" <<'PLIST'
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
    <key>CFBundleExecutable</key>
    <string>vizdaw-gpui</string>
    <key>CFBundleIdentifier</key>
    <string>org.vizdaw.gpui.dev</string>
    <key>CFBundleName</key>
    <string>VizDAW GPUI</string>
    <key>CFBundlePackageType</key>
    <string>APPL</string>
    <key>NSHighResolutionCapable</key>
    <true/>
    <key>NSMicrophoneUsageDescription</key>
    <string>VizDAW records audio from your audio interface or microphone into armed tracks.</string>
    <key>CFBundleDocumentTypes</key>
    <array>
        <dict>
            <key>CFBundleTypeName</key><string>VizDAW Project</string>
            <key>CFBundleTypeRole</key><string>Editor</string>
            <key>LSHandlerRank</key><string>Owner</string>
            <key>LSTypeIsPackage</key><true/>
            <key>LSItemContentTypes</key><array><string>org.vizdaw.project</string></array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key><string>MIDI File</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key><array><string>public.midi-audio</string></array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key><string>MIDI Clip File</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key><array><string>org.vizdaw.midi-clip</string></array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key><string>DAWproject</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key><array><string>org.vizdaw.dawproject</string></array>
        </dict>
        <dict>
            <key>CFBundleTypeName</key><string>AAF</string>
            <key>CFBundleTypeRole</key><string>Viewer</string>
            <key>LSHandlerRank</key><string>Alternate</string>
            <key>LSItemContentTypes</key><array><string>org.vizdaw.aaf</string></array>
        </dict>
    </array>
    <key>UTExportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key><string>org.vizdaw.project</string>
            <key>UTTypeDescription</key><string>VizDAW Project</string>
            <key>UTTypeConformsTo</key><array><string>com.apple.package</string></array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key><array><string>vizdaw</string></array>
            </dict>
        </dict>
        <dict>
            <key>UTTypeIdentifier</key><string>org.vizdaw.midi-clip</string>
            <key>UTTypeDescription</key><string>MIDI Clip File</string>
            <key>UTTypeConformsTo</key><array><string>public.data</string></array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key><array><string>midi2</string></array>
            </dict>
        </dict>
    </array>
    <!-- DAWproject (plan 6d): an open format we read and write but do not
         own, so the type is imported, not exported. -->
    <key>UTImportedTypeDeclarations</key>
    <array>
        <dict>
            <key>UTTypeIdentifier</key><string>org.vizdaw.dawproject</string>
            <key>UTTypeDescription</key><string>DAWproject</string>
            <key>UTTypeConformsTo</key><array><string>public.zip-archive</string></array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key><array><string>dawproject</string></array>
            </dict>
        </dict>
        <!-- AAF (plan 6f): an interchange format we read and write but do
             not own. -->
        <dict>
            <key>UTTypeIdentifier</key><string>org.vizdaw.aaf</string>
            <key>UTTypeDescription</key><string>AAF</string>
            <key>UTTypeConformsTo</key><array><string>public.data</string></array>
            <key>UTTypeTagSpecification</key>
            <dict>
                <key>public.filename-extension</key><array><string>aaf</string></array>
            </dict>
        </dict>
    </array>
</dict>
</plist>
PLIST

# The version keys, from Cargo.toml and the commit count, in every mode.
plutil -insert CFBundleShortVersionString -string "$version" "$app/Contents/Info.plist"
plutil -insert CFBundleVersion -string "$build" "$app/Contents/Info.plist"
if [[ "$mode" == package ]]; then
    plutil -replace CFBundleIdentifier -string org.vizdaw.VizDAW "$app/Contents/Info.plist"
    plutil -replace CFBundleName -string VizDAW "$app/Contents/Info.plist"
    plutil -insert CFBundleDisplayName -string VizDAW "$app/Contents/Info.plist"
    plutil -insert LSMinimumSystemVersion -string 14.0 "$app/Contents/Info.plist"
fi

# The app's icon: glyph-39, drawn by scripts/make-icon.swift. Without the
# brand, macOS shows its default icon. The glyph's SVG itself is never copied
# into the bundle.
if [[ -n "$brand" ]]; then
    mkdir -p target/icon "$app/Contents/Resources"
    swiftc -O scripts/make-icon.swift -o target/icon/make-icon
    rm -rf target/icon/AppIcon.iconset
    target/icon/make-icon "$brand/glyph-39.svg" target/icon/AppIcon.iconset
    iconutil -c icns target/icon/AppIcon.iconset -o "$app/Contents/Resources/AppIcon.icns"
    plutil -insert CFBundleIconFile -string AppIcon "$app/Contents/Info.plist"
fi

# The bundled Multi-Q EQ: both builds in PlugIns, its licence texts and
# SOURCE.txt in Resources/Licences/Multi-Q, the bundles signed ad hoc.
licences="$app/Contents/Resources/Licences/Multi-Q"
mkdir -p "$app/Contents/PlugIns" "$licences"
ditto "$multiq/Multi-Q.clap" "$app/Contents/PlugIns/Multi-Q.clap"
ditto "$multiq/Multi-Q.component" "$app/Contents/PlugIns/Multi-Q.component"
ditto "$multiq/licences" "$licences"
diff -r "$multiq/licences" "$licences" >/dev/null || { echo "make-gpui-app: Multi-Q's licences were not copied whole" >&2; exit 1; }
# VizDAW's own licence beside Multi-Q's folder (VizDAW > Licences...), and the
# third-party notices of this build (a debug build has none).
cp LICENSE "$app/Contents/Resources/Licences/LICENSE"
if [[ "$mode" != debug ]]; then
    cp target/third-party/THIRD-PARTY.txt "$app/Contents/Resources/Licences/THIRD-PARTY.txt"
fi
codesign --force -s - "$app/Contents/PlugIns/Multi-Q.clap"
codesign --force -s - "$app/Contents/PlugIns/Multi-Q.component"
# No glyph SVG may ride along (the icon is only inside AppIcon.icns).
if [[ -n "$(find "$app" -name '*.svg' -print -quit)" ]]; then
    echo "make-gpui-app: an SVG is in $app" >&2
    exit 1
fi
# Seal the bundle last, after everything inside it is in place: an
# unsealed bundle opened from Finder reads as "damaged".
codesign --force -s - "$app"
echo "$app"
