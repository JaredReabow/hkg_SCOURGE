#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# 16_build_platform_image.sh — build a named platform release on top of the
# normal stage-1 pipeline. It does not replace build_all.sh; it sets the
# overlay variable that 04_repack_rootfs.sh consumes.
#
# TARGET: Ioniq 5 Gen5W_L (Linux), firmware NE_E.EUR.S5W_L.001.001.260128 (EU)
#
# Usage:
#   scripts/16_build_platform_image.sh toctou-v0.7 [--no-usb-image]
#   (Unsigned V0.3 is built by scripts/17_build_unsigned_v0_3.sh.)
#
# STATUS: experimental. The output is not car- or full-VM-validated and must
# not replace the default build-5 runbook.
#
# Requires the normal build inputs (01_stage_inputs.sh / 02_decrypt_rootfs.sh)
# and sudo/loop support for 08_build_usb_image.sh. The output is copied under
# out/<release>/ so the build-5 artifacts are not overwritten.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/lib.sh"
RELEASE=""
SKIP_USB=0
for arg in "$@"; do
    case "$arg" in
        --no-usb-image) SKIP_USB=1 ;;
        toctou-v0.7) RELEASE="$arg" ;;
        *) echo "usage: $0 <toctou-v0.7|unsigned-v0.3> [--no-usb-image]" >&2; exit 2 ;;
    esac
done
RELEASE="${RELEASE:-toctou-v0.7}"
case "$RELEASE" in
    toctou-v0.7|unsigned-v0.3) ;;
    *) echo "usage: $0 <toctou-v0.7|unsigned-v0.3>" >&2; exit 2 ;;
esac

[ -f "$WORK_DIR/stock-plain.tar.gz" ] || {
    echo "missing $WORK_DIR/stock-plain.tar.gz (run 01/02 first)" >&2; exit 1; }

echo "== build the platform binaries"
sh "$SCOURGE_ROOT/packages/manager/scripts/build.sh"

OVERLAY="$WORK_DIR/platform-overlay-$RELEASE"
rm -rf "$OVERLAY"
mkdir -p "$OVERLAY"
SCOURGE_ROOTFS_OVERLAY="$OVERLAY" \
    sh "$SCOURGE_ROOT/packages/manager/scripts/stage_overlay.sh" "$RELEASE" "$OVERLAY"
# stage_overlay prints the overlay list; keep it in the build log.

echo "== full stage-1 build with $RELEASE overlay"
SCOURGE_RELEASE="$RELEASE" SCOURGE_SKIP_USB_IMAGE="$SKIP_USB" \
    SCOURGE_ROOTFS_OVERLAY="$OVERLAY" bash "$HERE/build_all.sh"

DEST="$OUT_DIR/$RELEASE"
mkdir -p "$DEST"
for item in stage1.te2 usb.img regions.json package_second package_wrapper; do
    [ -e "$OUT_DIR/$item" ] || continue
    cp -a "$OUT_DIR/$item" "$DEST/"
done
sha256sum "$DEST"/stage1.te2 "$DEST"/usb.img 2>/dev/null || true
echo
echo "Built $RELEASE under $DEST"
echo "Record the new hashes in config/firmware_locks.env and the release notes."
echo "Do not reuse build-5 car-validation claims for this image."
