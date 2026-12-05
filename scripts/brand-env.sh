#!/usr/bin/env bash
# Sourced by scripts/make-gpui-app.sh (and any packager) before its first
# cargo build, which reads VIZDAW_BRAND_ICONS. It exports VIZDAW_BRAND_ICONS
# or unsets it, and sets `brand` (the icon folder, or empty). It exits for
# a refused setting (2) or a missing checkout under VIZDAW_REQUIRE_BRAND=1 (1).
# VIZDAW_NO_BRAND and VIZDAW_REQUIRE_BRAND take unset, empty or 1, nothing else:
# "true" must not pass a release off with the standard icons.
for v in VIZDAW_NO_BRAND VIZDAW_REQUIRE_BRAND; do
    case "${!v:-}" in
        ""|1) ;;
        *) echo "brand-env: $v must be unset, empty or 1 (it is \"${!v}\")" >&2; exit 2 ;;
    esac
done
brand=""
unset VIZDAW_BRAND_ICONS
if [[ "${VIZDAW_NO_BRAND:-}" == "1" ]]; then
    if [[ "${VIZDAW_REQUIRE_BRAND:-}" == "1" ]]; then
        echo "brand-env: VIZDAW_NO_BRAND and VIZDAW_REQUIRE_BRAND are both set" >&2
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
        echo "brand-env: no brand icons (VIZDAW_NO_BRAND=1 builds without them)" >&2
        exit 1
    fi
fi
