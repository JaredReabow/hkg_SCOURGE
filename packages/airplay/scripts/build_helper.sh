#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Build the small dynamic helper against the owner's vendor rootfs. The helper
# is not an OEM binary: it is our source, linked to the unit's glibc 2.25,
# libdns_sd and libivi-window-manager-api.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
REPO=$(cd "$ROOT/../.." && pwd)
R=${SCOURGE_ROOTFS:-${IONIQ_ROOTFS:-$REPO/work/rootfs}}
BUILD="$ROOT/build/helper"
OUT="$ROOT/build/airplay-helper"
CC=${CC:-gcc}

[ -d "$R" ] || { echo "ERROR: vendor rootfs not found: $R" >&2; exit 1; }
for file in \
    "$R/lib/libc-2.25.so" \
    "$R/usr/lib/Scrt1.o" \
    "$R/usr/lib/crti.o" \
    "$R/usr/lib/crtn.o" \
    "$R/app/lib/libivi-window-manager-api.so.1" \
    "$R/app/lib/libdns_sd.so" \
    "$R/usr/lib/libwayland-client.so.0"; do
    [ -e "$file" ] || { echo "ERROR: missing vendor file: $file" >&2; exit 1; }
done

rm -rf "$BUILD"
mkdir -p "$BUILD/lib"
ln -sf "$R/lib/libc-2.25.so" "$BUILD/lib/libc.so.6"
ln -sf "$R/lib/libdl-2.25.so" "$BUILD/lib/libdl.so.2"
ln -sf "$R/lib/libpthread-2.25.so" "$BUILD/lib/libpthread.so.0"
ln -sf "$R/lib/libm-2.25.so" "$BUILD/lib/libm.so.6"
ln -sf "$R/lib/librt-2.25.so" "$BUILD/lib/librt.so.1"
ln -sf "$R/app/lib/libivi-window-manager-api.so.1" \
       "$BUILD/lib/libivi-window-manager-api.so.1"
ln -sf "$R/app/lib/libdns_sd.so" "$BUILD/lib/libdns_sd.so"
ln -sf "$R/usr/lib/libwayland-client.so.0" "$BUILD/lib/libwayland-client.so.0"

"$CC" -std=gnu11 -O2 -Wall -Wextra -Werror -fno-stack-protector \
      -c "$ROOT/src/airplay_helper.c" -o "$BUILD/airplay_helper.o"

"$CC" -nostdlib -nostartfiles -o "$OUT" \
    "$BUILD/airplay_helper.o" \
    "$R/usr/lib/Scrt1.o" "$R/usr/lib/crti.o" "$R/usr/lib/crtn.o" \
    -L"$BUILD/lib" -Wl,-rpath-link,"$BUILD/lib" -Wl,--allow-shlib-undefined \
    -Wl,-rpath,/app/lib \
    -l:libivi-window-manager-api.so.1 \
    -l:libdns_sd.so \
    -l:libwayland-client.so.0 \
    -l:libc.so.6 \
    "$R/usr/lib/libc_nonshared.a" \
    -Wl,--dynamic-linker=/lib/ld-linux-x86-64.so.2

if command -v strip >/dev/null 2>&1; then
    strip --strip-unneeded "$OUT" 2>/dev/null || true
fi

bad=$(objdump -T "$OUT" 2>/dev/null | grep -E 'GLIBC_2\.(2[6-9]|[3-9][0-9])' || true)
if [ -n "$bad" ]; then
    echo "ERROR: helper requires symbols newer than the vendor glibc 2.25:" >&2
    printf '%s\n' "$bad" >&2
    exit 1
fi
if ! file "$OUT" | grep -q 'dynamically linked'; then
    echo "ERROR: helper is not a dynamic vendor binary" >&2
    file "$OUT" >&2
    exit 1
fi

echo "wrote $OUT"
