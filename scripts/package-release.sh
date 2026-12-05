#!/usr/bin/env bash
# Usage: scripts/package-release.sh            (macOS)
#        scripts/package-release.sh [--in-container]   (Linux)
#
# macOS: builds dist/VizDAW.app (scripts/make-gpui-app.sh package; VIZDAW_REQUIRE_BRAND
# and VIZDAW_NO_BRAND pass through), signs it (scripts/sign-macos.sh) and zips it as dist/VizDAW-<version>.zip for a
# GitHub release, then prints the zip's SHA-256.
# Linux: builds dist/linux/vizdaw_<version>_amd64.deb (scripts/package-linux.sh,
# with its --in-container and the same variables), checks its version and
# prints its SHA-256.
# One icon choice is required: VIZDAW_REQUIRE_BRAND=1 (the official package:
# the owner's glyphs, and a clean work tree) or VIZDAW_NO_BRAND=1 (the standard
# icons). On Linux --in-container is required, so the package is built against
# the glibc it names; VIZDAW_ALLOW_HOST_BUILD=1 allows a build on the host.
# It never publishes: making the GitHub release and uploading the files is
# the owner's step.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
cd "$root"

# The version comes from one place: [workspace.package] in the root
# Cargo.toml (the same read as make-gpui-app.sh).
version="$(awk '/^\[/{s=($0=="[workspace.package]")} s&&/^version[[:space:]]*=/{gsub(/.*=[[:space:]]*"|".*/,"");print;exit}' Cargo.toml)"
[ -n "$version" ] || { echo "package-release.sh: no version in Cargo.toml [workspace.package]" >&2; exit 1; }

[ -z "${VIZDAW_SIGN_DRY_RUN:-}" ] || {
    echo "package-release.sh: VIZDAW_SIGN_DRY_RUN is set; a dry run signs nothing, so it can't make a release. Unset it." >&2
    exit 2
}

# An explicit icon choice: neither (or both) must not fall back to the
# standard icons by default.
if [ "${VIZDAW_REQUIRE_BRAND:-}" = 1 ] && [ "${VIZDAW_NO_BRAND:-}" = 1 ]; then
    choice='both are'
elif [ "${VIZDAW_REQUIRE_BRAND:-}" = 1 ] || [ "${VIZDAW_NO_BRAND:-}" = 1 ]; then
    choice=one
else
    choice='neither is'
fi
[ "$choice" = one ] || {
    echo "package-release.sh: set exactly one of VIZDAW_REQUIRE_BRAND=1 (the owner's icons) or VIZDAW_NO_BRAND=1 (the standard icons); $choice set." >&2
    exit 2
}

# An official build names its commit, so its work tree must be that commit.
if [ "${VIZDAW_REQUIRE_BRAND:-}" = 1 ]; then
    changed="$(git status --porcelain | head -n 1)"
    [ -z "$changed" ] || {
        echo "package-release.sh: the work tree is not clean (first change: ${changed:3}), and an official build (VIZDAW_REQUIRE_BRAND=1) must be built from its commit; commit or discard it." >&2
        exit 1
    }
fi

case "$(uname -s)" in
    Linux)
        # Built in the image, whose glibc is the package's floor (2.39).
        case " $* " in
            *" --in-container "*) ;;
            *)
                [ "${VIZDAW_ALLOW_HOST_BUILD:-}" = 1 ] || {
                    echo "package-release.sh: on Linux build with --in-container (the image's glibc, 2.39, is the package's floor); VIZDAW_ALLOW_HOST_BUILD=1 builds on this host." >&2
                    exit 2
                }
                echo "package-release.sh: VIZDAW_ALLOW_HOST_BUILD=1: building on the host; the package may need a newer glibc than Ubuntu 24.04's." >&2
                ;;
        esac
        # No stale package from an earlier run may outlive a failed one.
        rm -f "dist/linux/vizdaw_${version}_amd64.deb"
        scripts/package-linux.sh "$@"
        deb="dist/linux/vizdaw_${version}_amd64.deb"
        [ -f "$deb" ] || { echo "package-release.sh: $deb was not made" >&2; exit 1; }
        shipped="$(dpkg-deb -f "$deb" Version)"
        [ "$shipped" = "$version" ] || {
            echo "package-release.sh: $deb says $shipped, Cargo.toml says $version" >&2
            exit 1
        }
        sha="$(sha256sum "$deb" | awk '{print $1}')"
        echo "packaged $deb"
        echo "SHA-256 $sha"
        exit 0
        ;;
    Darwin)
        [ $# -eq 0 ] || { echo "usage: scripts/package-release.sh (no arguments on macOS)" >&2; exit 2; }
        ;;
    *)
        echo "package-release.sh: macOS and Linux only (this is $(uname -s))" >&2
        exit 1
        ;;
esac

# No stale zip from an earlier run may outlive a failed one.
rm -f "dist/VizDAW-$version.zip"
scripts/make-gpui-app.sh package
# Signs (ad hoc without VIZDAW_SIGN_ID, and says so on stderr); with the profile
# too it notarizes and staples, so the zip below holds the stapled app.
scripts/sign-macos.sh dist/VizDAW.app

app="dist/VizDAW.app"
zip="dist/VizDAW-$version.zip"
shipped="$(plutil -extract CFBundleShortVersionString raw "$app/Contents/Info.plist")"
[ "$shipped" = "$version" ] || {
    echo "package-release.sh: $app says $shipped, Cargo.toml says $version" >&2
    exit 1
}
rm -f "$zip"
ditto -c -k --keepParent "$app" "$zip"
sha="$(shasum -a 256 "$zip" | awk '{print $1}')"
echo "packaged $zip"
echo "SHA-256 $sha"
