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

case "$(uname -s)" in
    Linux)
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
