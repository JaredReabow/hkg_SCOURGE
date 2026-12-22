#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Fixture test for 16_build_platform_image.sh: the inner build must receive a
# release-scoped OUT_DIR, an existing build-5 out/ tree must stay byte-
# identical, and unsigned-v0.3 must be delegated to script 17.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-build16.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

REPO="$TMP/repo"
mkdir -p "$REPO/scripts" "$REPO/config" "$REPO/packages/manager/scripts" \
         "$REPO/work" "$REPO/out/package_second" "$REPO/out/package_wrapper"
cp "$ROOT/scripts/16_build_platform_image.sh" "$REPO/scripts/"
cp "$ROOT/scripts/lib.sh" "$REPO/scripts/"
cp "$ROOT/config/firmware_locks.env" "$REPO/config/"
printf 'fixture\n' > "$REPO/work/stock-plain.tar.gz"

cat > "$REPO/packages/manager/scripts/build.sh" <<'EOF'
#!/bin/sh
printf 'build.sh\n' >> "$CALLS"
EOF
cat > "$REPO/packages/manager/scripts/stage_overlay.sh" <<'EOF'
#!/bin/sh
printf 'stage_overlay %s %s\n' "$1" "$2" >> "$CALLS"
mkdir -p "$2"
EOF
cat > "$REPO/scripts/build_all.sh" <<'EOF'
#!/bin/sh
printf 'build_all OUT_DIR=%s RELEASE=%s SKIP_USB=%s\n' \
    "$OUT_DIR" "$SCOURGE_RELEASE" "$SCOURGE_SKIP_USB_IMAGE" >> "$CALLS"
mkdir -p "$OUT_DIR/package_second" "$OUT_DIR/package_wrapper"
: > "$OUT_DIR/stage1.te2"
: > "$OUT_DIR/AppUpgrade.patched.te2"
: > "$OUT_DIR/regions.json"
[ "$SCOURGE_SKIP_USB_IMAGE" = 1 ] || : > "$OUT_DIR/usb.img"
EOF

# Build-5 sentinels: a release build must not touch any of these.
printf 'build5-stage1\n' > "$REPO/out/stage1.te2"
printf 'build5-wrapper\n' > "$REPO/out/AppUpgrade.patched.te2"
printf 'build5-package-second\n' > "$REPO/out/package_second/marker"
printf 'build5-package-wrapper\n' > "$REPO/out/package_wrapper/marker"
mkdir -p "$TMP/expected"
cp -R "$REPO/out" "$TMP/expected/out"

CALLS="$TMP/calls" WORK_DIR="$REPO/work" OUT_DIR="$REPO/out" \
    sh "$REPO/scripts/16_build_platform_image.sh" toctou-v0.7 --no-usb-image
[ -f "$TMP/calls" ]
grep -F "build_all OUT_DIR=$REPO/out/toctou-v0.7 RELEASE=toctou-v0.7 SKIP_USB=1" \
    "$TMP/calls" >/dev/null
[ -f "$REPO/out/toctou-v0.7/stage1.te2" ]
[ -f "$REPO/out/toctou-v0.7/AppUpgrade.patched.te2" ]
[ -f "$REPO/out/toctou-v0.7/regions.json" ]
[ -d "$REPO/out/toctou-v0.7/package_second" ]
[ -d "$REPO/out/toctou-v0.7/package_wrapper" ]
[ ! -e "$REPO/out/toctou-v0.7/usb.img" ]
for f in stage1.te2 AppUpgrade.patched.te2 package_second/marker \
         package_wrapper/marker; do
    cmp -s "$TMP/expected/out/$f" "$REPO/out/$f" || {
        echo "FAIL: build-5 out/$f changed" >&2
        exit 1; }
done

cp "$TMP/calls" "$TMP/calls.before"
if WORK_DIR="$REPO/work" OUT_DIR="$REPO/out" \
       sh "$REPO/scripts/16_build_platform_image.sh" unsigned-v0.3 \
       >"$TMP/unsigned.out" 2>&1; then
    echo "FAIL: unsigned-v0.3 was not rejected" >&2
    exit 1
fi
grep -q '17_build_unsigned_v0_3.sh' "$TMP/unsigned.out"
cmp -s "$TMP/calls" "$TMP/calls.before" || {
    echo "FAIL: unsigned-v0.3 rejection ran the build" >&2; exit 1; }

echo "PASS: platform image build is release-scoped and V0.3 is delegated"
