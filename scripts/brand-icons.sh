#!/usr/bin/env bash
# Writes the owner's brand glyphs into <out-dir>, for a build with
# VIZDAW_BRAND_ICONS set to it. The glyphs are all rights reserved: they
# come from a checkout of the symbiotic-design repo and are never in this
# one, so <out-dir> must be under target/, which git ignores.
#
# The checkout is VIZDAW_BRAND_SOURCE, or symbiotic-design beside this repo.
# The files are read from the commit below, never from its working tree.
# Nothing is written to the checkout, and the network is never used.
#
# Exit 3: there is no checkout. Forks have none and need none.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd -P)"
tag="0.2.4"
commit="e6855b94026b6e1018a0e938293e159123effac4"
# 05, 10 and 40 are in the app (vizdaw-app build.rs); 39 is the app's icon.
glyphs=(05 10 39 40)

die() { echo "brand-icons: $1" >&2; exit "${2:-1}"; }

[[ $# -eq 1 && -n "$1" ]] || { echo "usage: brand-icons.sh <out-dir under target/>" >&2; exit 2; }
case "$1" in
    /*) out="$1" ;;
    *) out="$(pwd -P)/${1#./}" ;;
esac
[[ "$out" == "$root/target/"?* && "/$out/" != */../* ]] || die "$1 is not under $root/target/" 2

source="${VIZDAW_BRAND_SOURCE:-$root/../symbiotic-design}"
[[ -e "$source/.git" ]] || die "no symbiotic-design checkout at $source" 3
# Objects a partial clone lacks are not fetched. Git before 2.44 doesn't know
# GIT_NO_LAZY_FETCH; with no protocol allowed its fetch is refused.
export GIT_NO_LAZY_FETCH=1 GIT_ALLOW_PROTOCOL=none GIT_OPTIONAL_LOCKS=0
found="$(git -C "$source" rev-parse --verify "$tag^{commit}")" || die "$source has no tag $tag"
[[ "$found" == "$commit" ]] || die "tag $tag in $source is $found, not $commit"

mkdir -p "$out"
# A link under target/ could still lead out of it.
out="$(cd "$out" && pwd -P)"
[[ "$out" == "$(cd "$root/target" && pwd -P)/"?* ]] || die "$1 leads out of $root/target/" 2
for n in "${glyphs[@]}"; do
    path="icons/svg/glyph-$n.svg"
    file="$out/glyph-$n.svg"
    blob="$(git -C "$source" rev-parse --verify "$commit:$path")"
    # A file that is right already keeps its date, so cargo builds nothing.
    if [[ ! -f "$file" || -L "$file" || "$(git hash-object --no-filters "$file")" != "$blob" ]]; then
        rm -f "$file"
        git -C "$source" show --no-textconv "$commit:$path" > "$file"
    fi
done
