#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# 09_preflight.sh — offline go/no-go gate before any deployment.
#
#   A. stage-1 rootfs envelope: size/IV/integrity/decrypt/tar/message/eleven stubs + SMACK
#   B. package_second:  stock USB wrapper, stubs in the rootfs
#   C. package_wrapper: patched USB wrapper, stubs in both
#   D. USB image:       usb.img + regions.json (skipped only when
#                       SCOURGE_SKIP_USB_IMAGE=1, the same flag the build uses)
#   E. release inventory (OUT_DIR/clean.json): every shipped file with sha256
#      and size, no missing artifact and no unlisted file under a shipped root
#   F. SBOM coverage: every inventory artifact is accounted for by a component
#      in release/clean.sbom.json or by a reasoned exemption
#
# Every required artifact is checked before the pass line prints: a build
# that is missing a variant, a file or a hash pin fails here, not on the USB
# stick. Plus the binary-sanity gate: every ELF the packages ship must be
# statically linked (except tweaks_persist, which is vendor-dynamic by
# design — see docs/07-packages.md, toolchain policy).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/lib.sh"
load_te2_key
need_venv

INVENTORY="$OUT_DIR/clean.json"
if [ "${SCOURGE_SKIP_USB_IMAGE:-0}" = 1 ]; then
    USB_SKIP_ARGS=(--skip-usb)
    USB_REQUIRED=0
else
    USB_SKIP_ARGS=()
    USB_REQUIRED=1
fi
INVENTORY_ARGS=(--out-dir "$OUT_DIR" --out "$INVENTORY")

die_missing() {
    echo "ERROR: PREFLIGHT: missing $1" >&2
    echo "  build it with $2" >&2
    echo "PREFLIGHT: FAIL" >&2
    exit 1
}

if [ ! -f "$OUT_DIR/stage1.te2" ]; then
    die_missing "$OUT_DIR/stage1.te2" "scripts/04_repack_rootfs.sh"
fi
echo "########## A. stage-1 rootfs"
"$PYTHON" "$HERE/05_verify_rootfs.py" --container "$OUT_DIR/stage1.te2"

if [ ! -d "$OUT_DIR/package_second" ]; then
    die_missing "$OUT_DIR/package_second" "scripts/06_build_package.sh"
fi
echo
echo "########## B. package_second (stock wrapper)"
"$PYTHON" "$SCOURGE_ROOT/verify/verify_package.py" \
    --variant second \
    --package "$OUT_DIR/package_second" \
    --stock "$STOCK_PACKAGE" \
    --container "$OUT_DIR/stage1.te2" \
    --ver "$OUT_DIR/package_second/$VER_FILE"

if [ ! -d "$OUT_DIR/package_wrapper" ]; then
    die_missing "$OUT_DIR/package_wrapper" "scripts/06_build_package.sh"
fi
echo
echo "########## C. package_wrapper (patched wrapper)"
"$PYTHON" "$SCOURGE_ROOT/verify/verify_package.py" \
    --variant wrapper \
    --package "$OUT_DIR/package_wrapper" \
    --stock "$STOCK_PACKAGE" \
    --container "$OUT_DIR/stage1.te2" \
    --ver "$OUT_DIR/package_wrapper/$VER_FILE"

echo
if [ "$USB_REQUIRED" = 1 ]; then
    echo "########## D. USB image"
    [ -f "$OUT_DIR/usb.img" ] ||
        die_missing "$OUT_DIR/usb.img" "scripts/08_build_usb_image.sh"
    [ -f "$OUT_DIR/regions.json" ] ||
        die_missing "$OUT_DIR/regions.json" "scripts/08_build_usb_image.sh"
else
    echo "########## D. USB image skipped (SCOURGE_SKIP_USB_IMAGE=1)"
fi

echo
echo "########## E. release inventory"
if [ ! -f "$INVENTORY" ]; then
    die_missing "$INVENTORY" \
        "scripts/build_release_inventory.py --write --out-dir $OUT_DIR"
fi
"$PYTHON" "$HERE/build_release_inventory.py" --verify \
    "${INVENTORY_ARGS[@]}" "${USB_SKIP_ARGS[@]}"

echo
echo "########## F. SBOM coverage"
"$PYTHON" "$HERE/21_sbom.py" --check --inventory "$INVENTORY"

echo
echo "PREFLIGHT: OK"
