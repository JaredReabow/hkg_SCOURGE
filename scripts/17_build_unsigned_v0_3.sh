#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# 17_build_unsigned_v0_3.sh — build the Unsigned V0.3 normal-USB firmware
# package from the V0.7 patched rootfs plus scourge-micomd/scourge-logd.
#
# TARGET: Ioniq 5 Gen5W_L (Linux), firmware NE_E.EUR.S5W_L.001.001.260128 (EU)
#
# STATUS: experimental; not car- or full-VM-validated. The default runbook is
# still build 5.
#
# Prerequisite: a completed TOCTOU V0.7 build (work/stage1.padded.tar.gz and
# out/toctou-v0.7/AppUpgrade.patched.te2). The result is written under
# out/unsigned-v0.3/ and its own hash table is printed.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
source "$HERE/lib.sh"
need_venv
need_fetched
load_te2_key

SRC="$WORK_DIR/stage1.padded.tar.gz"
WRAPPER="$OUT_DIR/toctou-v0.7/AppUpgrade.patched.te2"
# Pre-release-scoped builders left the wrapper directly under out/; keep
# reading that layout for an existing V0.7 tree, but never write there.
if [ ! -f "$WRAPPER" ] && [ -f "$OUT_DIR/AppUpgrade.patched.te2" ]; then
    echo "WARNING: using legacy $OUT_DIR/AppUpgrade.patched.te2;" >&2
    echo "  re-run scripts/16_build_platform_image.sh to populate out/toctou-v0.7/." >&2
    WRAPPER="$OUT_DIR/AppUpgrade.patched.te2"
fi
OVERLAY="$WORK_DIR/platform-overlay-unsigned-v0.3"
DEST="$OUT_DIR/unsigned-v0.3"
WORK="$WORK_DIR/unsigned-v0.3"
ROOTFS="$WORK/rootfs"
TAR="$WORK/rootfs.tar"
GZ="$WORK/rootfs.tar.gz"
PADDED="$WORK/rootfs.padded.tar.gz"
TE2="$DEST/stage1.te2"

[ -f "$SRC" ] || { echo "missing $SRC (build TOCTOU V0.7 first)" >&2; exit 1; }
[ -f "$WRAPPER" ] || { echo "missing $WRAPPER (run 07_build_patched_usb_appupgrade.sh)" >&2; exit 1; }

echo "== stage the Unsigned V0.3 overlay"
rm -rf "$OVERLAY" "$WORK"
mkdir -p "$OVERLAY" "$WORK" "$DEST"
sh "$SCOURGE_ROOT/packages/manager/scripts/stage_overlay.sh" unsigned-v0.3 "$OVERLAY"

echo "== extract the V0.7 patched rootfs"
mkdir -p "$ROOTFS"
tar -xzf "$SRC" -C "$ROOTFS"
cp -a "$OVERLAY"/. "$ROOTFS"/
# Fixed mtimes for the new entries and their touched parents keep the TE2
# build deterministic without rewriting the whole vendor tree.
find "$ROOTFS/app/share/scourge" -exec touch -h -d @1794317608 {} +
for f in "$ROOTFS"/etc/systemd/system/scourge-*.service \
         "$ROOTFS"/etc/systemd/system/multi-user.target.wants/scourge-*.service; do
    [ -e "$f" ] || [ -L "$f" ] || continue
    touch -h -d @1794317608 "$f"
done
touch -d @1794317608 "$ROOTFS" "$ROOTFS/etc/systemd/system" \
    "$ROOTFS/etc/systemd/system/multi-user.target.wants"

echo "== deterministic tar (V0.7 rootfs + daemons)"
tar --sort=name --format=gnu --numeric-owner --owner=0 --group=0 \
    -C "$ROOTFS" -cf "$TAR" .
"$PYTHON" "$TOCTOU_REPO/pizero/chunkgz.py" "$TAR" "$GZ" 10 67108864
SZ=$(stat -c%s "$GZ")
[ "$SZ" -le "$GENUINE_BODY_SIZE" ] || {
    echo "ERROR: Unsigned V0.3 compressed rootfs is $SZ bytes, over $GENUINE_BODY_SIZE" >&2
    exit 1
}
cp "$GZ" "$PADDED"
truncate -s "$GENUINE_BODY_SIZE" "$PADDED"
"$PYTHON" "$TOCTOU_REPO/pizero/te2_encrypt.py" \
    "$PADDED" "$INPUT_DIR/mango-rootfs.tar.gz" "$TE2" "$GENUINE_BASENAME"

echo "== verify"
SCOURGE_RELEASE=unsigned-v0.3 "$PYTHON" "$HERE/05_verify_rootfs.py" --container "$TE2"

echo "== normal-USB package"
cp -f "$WRAPPER" "$DEST/AppUpgrade.patched.te2"
OUT_DIR="$DEST" bash "$HERE/06_build_package.sh"

echo "== release inventory (this lane builds no USB image)"
"$PYTHON" "$HERE/build_release_inventory.py" --write --out-dir "$DEST" \
    --release unsigned-v0.3 --skip-usb
OUT_DIR="$DEST" SCOURGE_RELEASE=unsigned-v0.3 SCOURGE_SKIP_USB_IMAGE=1 \
    bash "$HERE/09_preflight.sh"

echo "== hashes"
sha256sum "$TE2" "$PADDED" "$DEST/package_second/IONIQ5_EU.ver" \
    "$DEST/package_wrapper/IONIQ5_EU.ver"
stat -c '%s %n' "$TE2" "$PADDED" "$DEST/package_second/IONIQ5_EU.ver" \
    "$DEST/package_wrapper/IONIQ5_EU.ver"
