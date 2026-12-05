#!/usr/bin/env bash
# Usage: scripts/sign-macos.sh <VizDAW.app>
#
# Signs the app inside out, and notarizes it when there is a Developer ID.
#   VIZDAW_SIGN_ID         an identity in the keychain (a Developer ID Application)
#   VIZDAW_NOTARY_PROFILE  a `xcrun notarytool store-credentials` profile name
#   VIZDAW_SIGN_DRY_RUN=1  print the commands, in order, and run none of them
# It takes no password and prints none: the keychain holds the secrets.
#
# No VIZDAW_SIGN_ID: ad hoc signatures, and a notice on stderr. Exit 0.
# With it: the hardened runtime and a secure timestamp. The entitlements go on
# the app and vizdaw-scan only, because both load other people's plug-ins.
# With the profile too: a temporary zip goes to the notary service, the ticket
# is stapled, and Gatekeeper is asked. The final zip is made afterwards, by
# scripts/package-release.sh, from the stapled app.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"

app="${1:-}"
[ -n "$app" ] && [ -d "$app/Contents/MacOS" ] || { echo "usage: sign-macos.sh <VizDAW.app>" >&2; exit 2; }
app="${app%/}"
id="${VIZDAW_SIGN_ID:-}"
profile="${VIZDAW_NOTARY_PROFILE:-}"
dry="${VIZDAW_SIGN_DRY_RUN:-}"
entitlements="$root/packaging/macos/entitlements.plist"

# A command that is shown in a dry run and run otherwise.
run() {
    if [ "$dry" = 1 ]; then
        printf '+'
        printf ' %q' "$@"
        printf '\n'
    else
        "$@"
    fi
}

# Every Mach-O in the bundle must target macOS 14.0 (cargo does not fingerprint
# MACOSX_DEPLOYMENT_TARGET, so a stale build could say otherwise).
bad=0
while IFS= read -r -d '' f; do
    file -b "$f" | grep -q 'Mach-O' || continue
    versions="$(otool -l "$f" | awk '/^ *minos /{print $2}')"
    if [ -z "$versions" ]; then
        echo "sign-macos: $f has no minos (no build version)" >&2
        bad=1
        continue
    fi
    for v in $versions; do
        if [ "$v" != 14.0 ]; then
            echo "sign-macos: $f says minos $v, not 14.0" >&2
            bad=1
        fi
    done
done < <(find "$app" -type f -print0)
[ "$bad" = 0 ] || exit 1

if [ -z "$id" ]; then
    # Ad hoc, inner code first, then the app.
    for f in PlugIns/Multi-Q.clap PlugIns/Multi-Q.component MacOS/vizdaw-scan MacOS/vizdaw-mcp; do
        run codesign --force -s - "$app/Contents/$f"
    done
    run codesign --force -s - "$app"
    run codesign --verify --deep --strict "$app"
    [ -z "$profile" ] || echo "sign-macos: VIZDAW_NOTARY_PROFILE is set but VIZDAW_SIGN_ID is not: the profile was ignored, because there is no signing identity to notarize." >&2
    if [ "$dry" = 1 ]; then
        echo "DRY RUN: nothing was signed or notarized" >&2
        exit 0
    fi
    echo "NOT NOTARIZED: no Developer ID (VIZDAW_SIGN_ID is not set). macOS will ask people to allow VizDAW in System Settings › Privacy & Security." >&2
    exit 0
fi

if [ "$dry" != 1 ]; then
    security find-identity -v -p codesigning | grep -qF -- "$id" || {
        echo "sign-macos: no code-signing identity matches VIZDAW_SIGN_ID in the keychain" >&2
        exit 1
    }
fi

# vizdaw-scan never records: the app's entitlements without audio-input.
work="$(mktemp -d -t vizdaw-sign)"
trap 'rm -rf "$work"' EXIT
scan_ent="$work/entitlements-scan.plist"
cp "$entitlements" "$scan_ent"
# PlistBuddy: plutil reads the dots in the key as a key path.
/usr/libexec/PlistBuddy -c "Delete :com.apple.security.device.audio-input" "$scan_ent"
plutil -lint "$scan_ent" >/dev/null

sign=(codesign --force --options runtime --timestamp -s "$id")
for f in PlugIns/Multi-Q.clap PlugIns/Multi-Q.component; do
    run "${sign[@]}" "$app/Contents/$f"
done
run "${sign[@]}" --entitlements "$scan_ent" "$app/Contents/MacOS/vizdaw-scan"
run "${sign[@]}" "$app/Contents/MacOS/vizdaw-mcp"
run "${sign[@]}" --entitlements "$entitlements" "$app"
run codesign --verify --deep --strict "$app"

if [ "$dry" != 1 ]; then
    # The seal must carry this identity, not a stale ad hoc one.
    details="$(codesign -dvv "$app" 2>&1)"
    # An identity given as a SHA-1 hash is not in the Authority lines: then any
    # Authority line (an ad hoc seal has none) is the check.
    authority="$(printf '%s\n' "$details" | grep '^Authority=' || true)"
    [ -n "$authority" ] || { echo "sign-macos: $app has no signing Authority (still ad hoc?)" >&2; exit 1; }
    if ! printf '%s' "$id" | grep -Eq '^[0-9A-Fa-f]{40}$'; then
        printf '%s\n' "$authority" | grep -qF -- "$id" || {
            echo "sign-macos: the signature on $app does not name $id as its Authority" >&2
            exit 1
        }
    fi
fi

if [ -z "$profile" ]; then
    if [ "$dry" = 1 ]; then
        echo "DRY RUN: nothing was signed or notarized" >&2
        exit 0
    fi
    echo "SIGNED, NOT NOTARIZED: signed with the Developer ID, but VIZDAW_NOTARY_PROFILE is not set. macOS will still ask people to allow VizDAW in System Settings › Privacy & Security." >&2
    exit 0
fi

run ditto -c -k --keepParent "$app" "$work/VizDAW.zip"
if [ "$dry" = 1 ]; then
    run xcrun notarytool submit "$work/VizDAW.zip" --keychain-profile "$profile" --wait
else
    status=0
    out="$(xcrun notarytool submit "$work/VizDAW.zip" --keychain-profile "$profile" --wait 2>&1)" || status=$?
    sub="$(printf '%s\n' "$out" | awk '/^ *id:/{print $2; exit}')"
    if [ "$status" != 0 ]; then
        echo "$out" >&2
        echo "sign-macos: notarytool submit failed (exit $status). The log: xcrun notarytool log ${sub:-<submission-id>} --keychain-profile $profile" >&2
        exit 1
    fi
    echo "$out"
    if ! printf '%s\n' "$out" | grep -q 'status: Accepted'; then
        echo "sign-macos: notarization was not accepted. The log: xcrun notarytool log $sub --keychain-profile $profile" >&2
        exit 1
    fi
fi
run xcrun stapler staple "$app"
run spctl -a -vv "$app"
if [ "$dry" = 1 ]; then
    echo "DRY RUN: nothing was signed or notarized" >&2
    exit 0
fi
xcrun stapler validate "$app" || { echo "sign-macos: the ticket on $app does not validate" >&2; exit 1; }
echo "Notarized and stapled: $app" >&2
