# Packaging

## macOS

`scripts/package-release.sh` makes `dist/VizDAW-<version>.zip` and prints its
SHA-256. It runs `scripts/make-gpui-app.sh package`, which builds the release
app for macOS 14 and later and seals it ad hoc.

The package is **arm64 only** at 27.2.0: it is built for the machine that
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

## The 27.2.0 release list

In order, for the owner. Nothing here publishes by itself.

1. The parity checklist and the open manual checks (`docs/testing/manual-checks.md`):
   nothing open that blocks the release, on either platform.
2. Linux, before the release: L55 to L57 (live audio device, recording and MIDI
   on Linux) pass, and the PipeWire 0.3.65 declarations are checked by hand in
   a Debian 12 container.
3. The version in `[workspace.package]` of `Cargo.toml` is 27.2.0.
4. CI is green on the commit to release. The Mac build, the box build and the
   tag must all be that same commit: check `git rev-parse HEAD` on each, and
   put the tag on that commit.
5. The Mac: `VIZDAW_REQUIRE_BRAND=1 scripts/package-release.sh` (the clean work
   tree is required). The design checkout is read from `VIZDAW_BRAND_SOURCE`,
   or from `symbiotic-design` beside the repository. Add `VIZDAW_SIGN_ID` and `VIZDAW_NOTARY_PROFILE` once
   there is a Developer ID; until then the zip is ad hoc sealed.
6. The Linux box, in a git clone of the repository at that commit (not a
   copied tree: `scripts/package-linux.sh` refuses a tree that is not a git
   checkout):
   `VIZDAW_REQUIRE_BRAND=1 VIZDAW_BRAND_SOURCE=/mnt/ssd250/src/symbiotic-design scripts/package-release.sh --in-container`.
   The design checkout there must contain the pinned tag, and its commit must
   match the one pinned in `scripts/brand-icons.sh`.
7. The SHA-256 of both files, as the scripts print them: put them in the
   release notes.
7a. Windows: the CI artifact `vizdaw-windows-x64` from that same commit's run
   (the `windows` job), zipped as `VizDAW-<version>-windows-x64.zip`, with its
   SHA-256 in the release notes. The lab PC checks (the Windows section of
   `docs/testing/manual-checks.md`) are run from that download.
8. The install checks: M56 on a Mac that never had VizDAW (the zip) and L65 on
   the desktop (the .deb).
9. The owner tags `v27.2.0` and makes the GitHub release. The release workflow
   (`.github/workflows/release.yml`) builds standard-icon packages for a tag
   but never publishes them.

The package builds keep the `multiq-install` feature off, signed or not.

## Source

The licence (GPL-3.0-only) asks that the source be available to whoever gets a
package. Each package offers:

- VizDAW's own source: the tag it is built from (the .deb's copyright file
  names the commit and the repository).
- Multi-Q's: `Licences/Multi-Q/SOURCE.txt` in the app, and
  `/usr/share/vizdaw/Licences/Multi-Q/SOURCE.txt` in the .deb, say where the
  source is (Multi-Q is under the GNU GPL, version 3 or later; the JUCE in it
  is under the GNU AGPLv3).
- The Built-in Synth's sound font (in the .deb): its licence text is in
  `THIRD-PARTY.txt` under Sounds, and `scripts/fetch-soundfont.sh` writes the
  `SOURCE.txt` that says where the font comes from.
- The other third-party code: `THIRD-PARTY.txt` in the same Licences folder,
  shown by VizDAW > Licences.
