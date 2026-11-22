#!/bin/sh
# Wraps the release binary in a minimal .app so `open` can activate it
# (macOS 14+ does not let a shell-launched binary take focus).
set -e
cd "$(dirname "$0")/.."
cargo build --release
app=target/GPUISpike.app
mkdir -p "$app/Contents/MacOS"
cp target/release/gpui-spike "$app/Contents/MacOS/gpui-spike"
cat > "$app/Contents/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
<key>CFBundleExecutable</key><string>gpui-spike</string>
<key>CFBundleIdentifier</key><string>org.vizdaw.gpui-spike</string>
<key>CFBundleName</key><string>GPUI Spike</string>
<key>CFBundlePackageType</key><string>APPL</string>
<key>NSHighResolutionCapable</key><true/>
</dict></plist>
PLIST
echo "$app"
