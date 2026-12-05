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

`scripts/package-release.sh` needs exactly one of them set to `1`, so a release
never falls back to the standard icons by default:

```bash
VIZDAW_NO_BRAND=1 scripts/package-release.sh        # standard icons (the release workflow)
VIZDAW_REQUIRE_BRAND=1 scripts/package-release.sh   # the official package
```

`VIZDAW_REQUIRE_BRAND=1` also refuses a work tree that is not clean (the
package names its commit), on macOS and Linux. A standard-icon build may run on
a modified tree; the Mac's `CFBundleVersion` and the .deb's copyright file then
say "(modified)".

With `VIZDAW_NOTARY_PROFILE` but no `VIZDAW_SIGN_ID` the profile is ignored (the
script says so). When `notarytool submit` fails, the script prints the
`xcrun notarytool log <id> --keychain-profile <profile>` command that shows why.

## Linux

On Linux `scripts/package-release.sh --in-container` builds the .deb in the
Ubuntu 24.04 image, so it needs no newer glibc than 2.39. Without
`--in-container` the script stops, unless `VIZDAW_ALLOW_HOST_BUILD=1` builds on
the host (the package may then need a newer glibc). `scripts/package-linux.sh`
checks every shipped program and `Multi-Q.clap` against the fixed ceiling
GLIBC_2.39 (`scripts/check-glibc.sh`).
