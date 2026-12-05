#!/usr/bin/env bash
# Usage: scripts/check-glibc.sh <ceiling, e.g. 2.39> <elf>...
#
# Fails when an ELF needs a glibc newer than the ceiling, when objdump fails
# on it, or when it names no GLIBC_ version at all (a dynamic program always
# does, so none means the check saw nothing).
set -euo pipefail
ceiling="${1:?usage: check-glibc.sh <ceiling> <elf>...}"
shift
[ $# -gt 0 ] || { echo "usage: check-glibc.sh <ceiling> <elf>..." >&2; exit 2; }
bad=0
for elf in "$@"; do
    out="$(objdump -T "$elf")" || { echo "check-glibc: objdump -T failed on $elf" >&2; bad=1; continue; }
    need="$(printf '%s\n' "$out" | { grep -o 'GLIBC_[0-9][0-9.]*' || true; } | sed 's/GLIBC_//' | sort -V | tail -1)"
    if [ -z "$need" ]; then
        echo "check-glibc: $elf names no GLIBC_ version" >&2
        bad=1
    elif [ "$(printf '%s\n%s\n' "$need" "$ceiling" | sort -V | tail -1)" != "$ceiling" ]; then
        echo "check-glibc: $elf needs glibc $need; the ceiling is $ceiling" >&2
        bad=1
    fi
done
exit "$bad"
