#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Test for scripts/build_tools_image.sh: a real ext4 image is assembled from a
# tools tree without a loop device or root, the harness accepts the embedded
# manifest, a changed tools tree is rejected as stale, an image without a
# manifest is rejected, and an existing output path is refused.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
VM="$ROOT/tools/vm"

for tool in fakeroot truncate mke2fs debugfs python3; do
    if ! command -v "$tool" >/dev/null 2>&1; then
        echo "SKIP: $tool is required to assemble a tools image"
        exit 0
    fi
done

TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-toolsimg.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
fail() {
    echo "FAIL: $*" >&2
    exit 1
}

TOOLS="$TMP/toolsroot"
IMG="$TMP/tools.img"
mkdir -p "$TOOLS/nested"
printf '#!/bin/sh\necho phase4\n' > "$TOOLS/phase4.sh"
printf 'setup\n' > "$TOOLS/nested/setup.sh"

sh "$ROOT/scripts/build_tools_image.sh" "$IMG" --root "$TOOLS" --size 67108864 \
    >"$TMP/log" 2>"$TMP/err" || {
    cat "$TMP/log" "$TMP/err" >&2
    fail "tools image producer failed"
}
[ "$(tail -n 1 "$TMP/log")" = "tools image: $IMG" ] || {
    cat "$TMP/log" >&2
    fail "producer did not print the image path last"
}
[ -s "$IMG" ] || fail "no image written"

( cd "$VM" && python3 -m harness.tools check --image "$IMG" --root "$TOOLS" \
    --quiet ) || fail "harness.tools check rejected a fresh image"

# A changed tools tree must make the image stale, not silently accepted.
printf '#!/bin/sh\necho newer\n' > "$TOOLS/phase4.sh"
if ( cd "$VM" && python3 -m harness.tools check --image "$IMG" \
        --root "$TOOLS" --quiet ); then
    fail "harness.tools check accepted a stale image"
fi

# An image with no embedded manifest is never fresh.
PLAIN="$TMP/plain.img"
truncate -s 1048576 "$PLAIN"
if ( cd "$VM" && python3 -m harness.tools check --image "$PLAIN" \
        --root "$TOOLS" --quiet ); then
    fail "harness.tools check accepted an unmanifested image"
fi

# The harness image policy: never overwrite an existing output.
if sh "$ROOT/scripts/build_tools_image.sh" "$IMG" --root "$TOOLS" \
        --size 67108864 >"$TMP/log2" 2>&1; then
    fail "producer overwrote an existing image path"
fi
grep -F 'refusing output path' "$TMP/log2" >/dev/null || {
    cat "$TMP/log2" >&2
    fail "existing output was not refused by the harness policy"
}

echo "PASS: tools image is manifest-backed and a stale image is rejected"
