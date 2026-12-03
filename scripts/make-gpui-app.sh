#!/usr/bin/env bash
# Builds target/VizDAW-GPUI.app: a minimal dev wrapper around the GPUI
# app's binary. A shell-launched macOS binary cannot take focus; one
# inside an .app can. Not signed (but for the bundled Multi-Q, ad hoc),
# not for release. `vizctl launch --app target/VizDAW-GPUI.app` finds the
# binary through CFBundleExecutable.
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
brand=""
unset VIZDAW_BRAND_ICONS
if [[ "${VIZDAW_NO_BRAND:-}" == "1" ]]; then
    if [[ "${VIZDAW_REQUIRE_BRAND:-}" == "1" ]]; then
        echo "make-gpui-app: VIZDAW_NO_BRAND and VIZDAW_REQUIRE_BRAND are both set" >&2
        exit 2
    fi
else
    status=0
    scripts/brand-icons.sh target/brand-icons || status=$?
    if [[ "$status" == 0 ]]; then
        brand="$(pwd -P)/target/brand-icons"
        export VIZDAW_BRAND_ICONS="$brand"
    elif [[ "$status" == 3 && "${VIZDAW_REQUIRE_BRAND:-}" != "1" ]]; then
        echo "standard icons only: no symbiotic-design checkout" >&2
    else
        echo "make-gpui-app: no brand icons (VIZDAW_NO_BRAND=1 builds without them)" >&2
        exit 1
    fi
fi

profile="${1:-debug}"
# `screenshot`: ui.screenshot draws the window offscreen (GPUI's
# render_to_image, behind its test-support feature at this pin).
case "$profile" in
    debug) cargo build -p vizdaw-gpui --features screenshot && cargo build -p vizdaw-scan -p vizdaw-mcp ;;
    release) cargo build -p vizdaw-gpui --release --features screenshot && cargo build -p vizdaw-scan -p vizdaw-mcp --release ;;
    *) echo "usage: make-gpui-app.sh [debug|release]" >&2; exit 2 ;;
esac

app="target/VizDAW-GPUI.app"
rm -rf "$app"
mkdir -p "$app/Contents/MacOS"
cp "target/$profile/vizdaw-gpui" "$app/Contents/MacOS/vizdaw-gpui"
# The plug-in scanner the catalog runs, next to the app binary
# (vizdaw-app session.rs `live_catalog`).
cp "target/$profile/vizdaw-scan" "$app/Contents/MacOS/vizdaw-scan"
# Co-Producer's server, next to the app binary, where Settings ›
# Co-Producer points to it and the app checks its signature
# (vizdaw-gpui co_producer/live.rs `server_path`).
cp "target/$profile/vizdaw-mcp" "$app/Contents/MacOS/vizdaw-mcp"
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

# The app's icon, as scripts/make-app.sh made it: glyph-39, drawn by
# scripts/make-icon.swift. Without the brand, macOS shows its default icon.
if [[ -n "$brand" ]]; then
    mkdir -p target/icon "$app/Contents/Resources"
    swiftc -O scripts/make-icon.swift -o target/icon/make-icon
    rm -rf target/icon/AppIcon.iconset
    target/icon/make-icon "$brand/glyph-39.svg" target/icon/AppIcon.iconset
    iconutil -c icns target/icon/AppIcon.iconset -o "$app/Contents/Resources/AppIcon.icns"
    plutil -insert CFBundleIconFile -string AppIcon "$app/Contents/Info.plist"
fi

# The bundled Multi-Q EQ, as scripts/make-app.sh bundles it: both builds in
# PlugIns, its licence texts and SOURCE.txt in Resources/Licences/Multi-Q,
# the bundles signed ad hoc. A missing build is made with
# scripts/build-multiq.sh; if that fails, so does this.
multiq="target/multiq/out"
if [[ ! -d "$multiq/Multi-Q.clap" || ! -d "$multiq/Multi-Q.component" || ! -d "$multiq/licences" ]]; then
    echo "make-gpui-app: $multiq is missing; running scripts/build-multiq.sh" >&2
    scripts/build-multiq.sh || { echo "make-gpui-app: scripts/build-multiq.sh failed" >&2; exit 1; }
fi
for f in Multi-Q.clap Multi-Q.component licences; do
    [[ -d "$multiq/$f" ]] || { echo "make-gpui-app: $multiq/$f is missing" >&2; exit 1; }
done
licences="$app/Contents/Resources/Licences/Multi-Q"
mkdir -p "$app/Contents/PlugIns" "$licences"
ditto "$multiq/Multi-Q.clap" "$app/Contents/PlugIns/Multi-Q.clap"
ditto "$multiq/Multi-Q.component" "$app/Contents/PlugIns/Multi-Q.component"
ditto "$multiq/licences" "$licences"
# VizDAW's own licence beside Multi-Q's folder (VizDAW > Licences...), as
# scripts/make-app.sh did. THIRD-PARTY.txt for this build waits for
# packaging (docs/feature-backlog.md).
cp LICENSE "$app/Contents/Resources/Licences/LICENSE"
codesign --force -s - "$app/Contents/PlugIns/Multi-Q.clap"
codesign --force -s - "$app/Contents/PlugIns/Multi-Q.component"
# Seal the bundle last, after everything inside it is in place: an
# unsealed bundle opened from Finder reads as "damaged".
codesign --force -s - "$app"
echo "$app"
