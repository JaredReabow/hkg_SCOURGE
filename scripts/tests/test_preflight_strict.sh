#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Fixture test for 09_preflight.sh: the gate must fail closed when a required
# variant, the USB image or the release inventory is absent, when a file under
# a shipped root is not inventoried, and when an inventoried file changed.
# A complete scratch OUT_DIR must still pass.
#
# The rootfs/package verifiers are stubbed (they need real firmware), so this
# test exercises the gate itself: presence, inventory hashes, SBOM coverage.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-preflight.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

FIXTURE="$TMP/repo"
OUT="$TMP/out"
mkdir -p "$FIXTURE/scripts" "$FIXTURE/verify" "$FIXTURE/config" \
         "$FIXTURE/release" "$FIXTURE/.venv/bin" "$OUT"
cp "$ROOT/scripts/09_preflight.sh" "$ROOT/scripts/lib.sh" \
   "$ROOT/scripts/build_release_inventory.py" "$ROOT/scripts/21_sbom.py" \
   "$FIXTURE/scripts/"
cp "$ROOT/config/firmware_locks.env" "$FIXTURE/config/"
cp "$ROOT/release/clean.sbom.json" "$FIXTURE/release/"

# Stand-in venv interpreter and verifiers: the gate logic is under test, not
# the firmware checks (they need an owner-built package and rootfs).
cat > "$FIXTURE/.venv/bin/python" <<'EOF'
#!/bin/sh
exec python3 "$@"
EOF
cat > "$FIXTURE/scripts/05_verify_rootfs.py" <<'EOF'
import sys
sys.exit(0)
EOF
cat > "$FIXTURE/verify/verify_package.py" <<'EOF'
import sys
sys.exit(0)
EOF
chmod +x "$FIXTURE/.venv/bin/python"

KEY=000102030405060708090a0b0c0d0e0f
fail() {
    echo "FAIL: $*" >&2
    exit 1
}

make_release() {
    printf 'stage1\n' > "$OUT/stage1.te2"
    for variant in second wrapper; do
        mkdir -p "$OUT/package_$variant/HU/images"
        printf '%s BUILD\n' "$variant" > "$OUT/package_$variant/BUILD.txt"
        printf '%s MANIFEST\n' "$variant" > "$OUT/package_$variant/MANIFEST.sha256"
        printf '%s rootfs\n' "$variant" \
            > "$OUT/package_$variant/HU/images/mango-rootfs.tar.gz"
    done
    printf 'usb image\n' > "$OUT/usb.img"
    printf '[]\n' > "$OUT/regions.json"
}

write_inventory() {
    python3 "$FIXTURE/scripts/build_release_inventory.py" --write --out-dir "$OUT" \
        "$@" >/dev/null
}

run_preflight() {
    OUT_DIR="$OUT" TE2_CONTENT_KEY="$KEY" bash "$FIXTURE/scripts/09_preflight.sh"
}

expect_ok() {
    if ! run_preflight >"$TMP/log" 2>&1; then
        cat "$TMP/log" >&2
        fail "preflight refused a complete release"
    fi
    grep -F 'PREFLIGHT: OK' "$TMP/log" >/dev/null ||
        fail "preflight passed without the OK line"
}

expect_fail_naming() {
    needle=$1
    if run_preflight >"$TMP/log" 2>&1; then
        cat "$TMP/log" >&2
        fail "preflight passed, expected failure for $needle"
    fi
    grep -F "$needle" "$TMP/log" >/dev/null || {
        cat "$TMP/log" >&2
        fail "failure did not name $needle"
    }
    if grep -F 'PREFLIGHT: OK' "$TMP/log" >/dev/null; then
        fail "preflight printed OK on a failed build ($needle)"
    fi
}

make_release
write_inventory
expect_ok

rm -rf "$OUT/package_second"
expect_fail_naming "$OUT/package_second"
make_release
write_inventory

rm -rf "$OUT/package_wrapper"
expect_fail_naming "$OUT/package_wrapper"
make_release
write_inventory

rm -f "$OUT/usb.img"
expect_fail_naming "$OUT/usb.img"
make_release
write_inventory

printf 'not in the inventory\n' > "$OUT/package_wrapper/EXTRA.bin"
expect_fail_naming "$OUT/package_wrapper/EXTRA.bin"
rm -f "$OUT/package_wrapper/EXTRA.bin"

printf 'SECOND BUILD\n' > "$OUT/package_second/BUILD.txt"
expect_fail_naming "sha256"
write_inventory

rm -f "$OUT/clean.json"
expect_fail_naming "$OUT/clean.json"
write_inventory
expect_ok

# The USB image may be absent only when the build says so, and then the
# inventory must have been written with the same --skip-usb.
rm -f "$OUT/usb.img" "$OUT/regions.json"
write_inventory --skip-usb
OUT_DIR="$OUT" TE2_CONTENT_KEY="$KEY" SCOURGE_SKIP_USB_IMAGE=1 \
    bash "$FIXTURE/scripts/09_preflight.sh" >"$TMP/log" 2>&1 || {
    cat "$TMP/log" >&2
    fail "preflight refused a --skip-usb build"
}
grep -F 'PREFLIGHT: OK' "$TMP/log" >/dev/null ||
    fail "skip-usb preflight passed without the OK line"

# A skip-USB inventory must not pass for a build that claims the image.
printf 'usb image\n' > "$OUT/usb.img"
printf '[]\n' > "$OUT/regions.json"
if run_preflight >"$TMP/log" 2>&1; then
    fail "preflight accepted a skip-usb inventory with the USB image required"
fi
grep -F 'roots' "$TMP/log" >/dev/null || {
    cat "$TMP/log" >&2
    fail "root mismatch was not explained"
}

echo "PASS: preflight is fail-closed on missing, extra and changed artifacts"
