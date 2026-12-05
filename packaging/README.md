# Packaging

## macOS

`scripts/package-release.sh` makes `dist/VizDAW-<version>.zip` and prints its
SHA-256. It runs `scripts/make-gpui-app.sh package`, which builds the release
app for macOS 14 and later and seals it ad hoc.

The package is **arm64 only** at 27.1.0: it is built for the machine that
makes it (an Arm-based Mac), so Intel Macs are not supported. A universal
build is on the backlog ("Universal Mac build").

Without a Developer ID (`VIZDAW_SIGN_ID`) the app is not notarized, and macOS
asks people to allow it in System Settings > Privacy & Security.
`VIZDAW_REQUIRE_BRAND=1` stops the build when the owner's brand glyphs are
missing; `VIZDAW_NO_BRAND=1` builds with the standard icons. Both take only
`1` (or unset or empty).
