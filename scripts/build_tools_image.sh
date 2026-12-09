#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# build_tools_image.sh — assemble a manifest-backed tools image for the VM
# harness.
#
#   sh scripts/build_tools_image.sh OUT.img [--root DIR] [--size BYTES] [--reserved]
#
# The tools tree (default tools/vm/toolsroot, populated by
# tools/vm/build_research_tools.sh) is hashed into `manifest.json`, then
# written into a plain ext4 image with `mke2fs -d`. That needs neither a loop
# device nor root: `fakeroot` supplies root-owned entries. Run as root only if
# fakeroot is unavailable. The image is accepted only after
# `python3 -m harness.tools check` passes, and the script prints the image
# path as its last line.
#
# No sudo is used. The output path must not exist yet (harness image policy);
# `--reserved` is for a caller that already ran `harness.images reserve` on it
# (tools/vm/build_tools.sh reserves before compiling helpers, so a bad output
# path is rejected without a build).
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
REPO=$(CDPATH= cd -- "$HERE/.." && pwd)
VM="$REPO/tools/vm"
TOOLSROOT="$VM/toolsroot"
SIZE=${TOOLS_IMAGE_SIZE:-}
OUT=""
RESERVED=0

usage() {
    cat >&2 <<EOF
usage: sh scripts/build_tools_image.sh OUT.img [--root DIR] [--size BYTES] [--reserved]

  --root DIR    tools tree to hash and ship (default tools/vm/toolsroot)
  --size BYTES  image size; default: tree size + 25% + 32 MiB (200 MiB floor),
                or \$TOOLS_IMAGE_SIZE
EOF
}

die() {
    echo "build_tools_image: $*" >&2
    exit 1
}

while [ $# -gt 0 ]; do
    case $1 in
        --root) [ $# -ge 2 ] || { usage; exit 2; }; TOOLSROOT=$2; shift 2 ;;
        --size) [ $# -ge 2 ] || { usage; exit 2; }; SIZE=$2; shift 2 ;;
        --reserved) RESERVED=1; shift ;;
        -h|--help) usage; exit 0 ;;
        -*) usage; exit 2 ;;
        *)
            [ -z "$OUT" ] || { usage; exit 2; }
            OUT=$1
            shift
            ;;
    esac
done
[ -n "$OUT" ] || { usage; exit 2; }
OUT_PARENT=$(CDPATH= cd -- "$(dirname -- "$OUT")" 2>/dev/null && pwd) ||
    die "missing output directory: $(dirname -- "$OUT")"
OUT="$OUT_PARENT/$(basename -- "$OUT")"

TOOLSROOT=$(CDPATH= cd -- "$TOOLSROOT" 2>/dev/null && pwd) ||
    die "missing tools tree: $TOOLSROOT
  build it with sh tools/vm/build_research_tools.sh"
[ -n "$(ls -A "$TOOLSROOT" 2>/dev/null)" ] || die "tools tree is empty: $TOOLSROOT"
for tool in python3 truncate mke2fs debugfs; do
    command -v "$tool" >/dev/null 2>&1 ||
        die "missing $tool (e2fsprogs/coreutils/python3 required)"
done
if command -v fakeroot >/dev/null 2>&1; then
    ROOTCMD="fakeroot"
elif [ "$(id -u)" = 0 ]; then
    ROOTCMD=""
else
    die "needs fakeroot for root-owned ext4 entries (or run as root):
  sudo apt install fakeroot"
fi

# Same image policy as every other harness output: a new local regular file,
# never an existing path and never on the shared backing-image tree.
if [ "$RESERVED" = 1 ]; then
    [ -f "$OUT" ] || die "--reserved needs the caller's reserved empty file: $OUT"
else
    ( cd "$VM" && python3 -m harness.images reserve "$OUT" ) ||
        die "refusing output path: $OUT"
fi

if [ -z "$SIZE" ]; then
    BYTES=$(du -sb "$TOOLSROOT" | cut -f1)
    SIZE=$((BYTES + BYTES / 4 + 32 * 1024 * 1024))
    FLOOR=$((200 * 1024 * 1024))
    [ "$SIZE" -lt "$FLOOR" ] && SIZE=$FLOOR
fi
case $SIZE in
    ''|*[!0-9]*) die "image size must be a byte count: $SIZE" ;;
esac

echo "== manifest for $TOOLSROOT"
( cd "$VM" && python3 -m harness.tools manifest --root "$TOOLSROOT" )

echo "== ext4 image $OUT ($SIZE bytes, no loop device)"
truncate -s "$SIZE" "$OUT"
# shellcheck disable=SC2086  # ROOTCMD is intentionally empty when root
$ROOTCMD mke2fs -t ext4 -F -q -b 4096 -I 256 \
    -O none,has_journal,ext_attr,resize_inode,dir_index,filetype,extent,flex_bg,sparse_super,large_file,huge_file,dir_nlink,extra_isize \
    -E lazy_itable_init=0,lazy_journal_init=0,root_owner=0:0 \
    -d "$TOOLSROOT" "$OUT"

if command -v e2fsck >/dev/null 2>&1; then
    e2fsck -fn "$OUT" >/dev/null || die "e2fsck rejected $OUT"
fi

( cd "$VM" && python3 -m harness.tools check --image "$OUT" \
    --root "$TOOLSROOT" --quiet ) ||
    die "embedded manifest does not match $TOOLSROOT; image rejected"

echo "tools image: $OUT"
