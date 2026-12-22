#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Build airplay-audio: a vendor-GStreamer appsrc helper for raw AAC frames.
# The helper is compiled with the builder's GStreamer headers (the unit has no
# headers) but links the unit's GStreamer/glib/glibc at runtime.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
REPO=$(cd "$ROOT/../.." && pwd)
R=${SCOURGE_ROOTFS:-${IONIQ_ROOTFS:-$REPO/work/rootfs}}
BUILD="$ROOT/build/audio"
OUT="$ROOT/build/airplay-audio"
HOST_OUT="$ROOT/build/airplay-audio-host"
CC=${CC:-gcc}
HOST_BUILD=0

while [ "$#" -gt 0 ]; do
    case "$1" in
        --host) HOST_BUILD=1 ;;
        -h|--help)
            echo "usage: $0 [--host]"
            exit 0
            ;;
        *)
            echo "ERROR: unknown argument: $1" >&2
            exit 2
            ;;
    esac
    shift
done

rm -rf "$BUILD"
mkdir -p "$BUILD"

CFLAGS="$(pkg-config --cflags gstreamer-app-1.0 gstreamer-1.0)"

echo "== compiling airplay_audio.c"
"$CC" -std=gnu11 -O2 -Wall -Wextra -Werror -fno-stack-protector \
    $CFLAGS -c "$ROOT/src/airplay_audio.c" -o "$BUILD/airplay_audio.o"

if [ "$HOST_BUILD" = 1 ]; then
    echo "== linking the host test build"
    "$CC" -o "$HOST_OUT" "$BUILD/airplay_audio.o" \
        $(pkg-config --libs gstreamer-app-1.0 gstreamer-1.0)
    echo "wrote $HOST_OUT"
    exit 0
fi

[ -d "$R" ] || { echo "ERROR: vendor rootfs not found: $R" >&2; exit 1; }
for file in \
    "$R/lib/libc-2.25.so" \
    "$R/lib/libdl-2.25.so" \
    "$R/lib/libpthread-2.25.so" \
    "$R/lib/libm-2.25.so" \
    "$R/lib/librt-2.25.so" \
    "$R/usr/lib/Scrt1.o" \
    "$R/usr/lib/crti.o" \
    "$R/usr/lib/crtn.o" \
    "$R/usr/lib/libc_nonshared.a"; do
    [ -e "$file" ] || { echo "ERROR: missing vendor file: $file" >&2; exit 1; }
done

mkdir -p "$BUILD/lib"
ln -sf "$R/lib/libc-2.25.so" "$BUILD/lib/libc.so.6"
ln -sf "$R/lib/libdl-2.25.so" "$BUILD/lib/libdl.so.2"
ln -sf "$R/lib/libpthread-2.25.so" "$BUILD/lib/libpthread.so.0"
ln -sf "$R/lib/libm-2.25.so" "$BUILD/lib/libm.so.6"
ln -sf "$R/lib/librt-2.25.so" "$BUILD/lib/librt.so.1"
for lib in \
    libgstapp-1.0.so.0 libgstbase-1.0.so.0 libgstreamer-1.0.so.0 \
    libgobject-2.0.so.0 libglib-2.0.so.0 libgmodule-2.0.so.0 \
    libgthread-2.0.so.0 libffi.so.6 libpcre.so.1; do
    for dir in "$R/usr/lib" "$R/lib"; do
        if [ -e "$dir/$lib" ]; then
            ln -sf "$dir/$lib" "$BUILD/lib/$lib"
            break
        fi
    done
    [ -e "$BUILD/lib/$lib" ] || {
        echo "ERROR: vendor library missing: $lib" >&2
        exit 1
    }
done

echo "== linking against the vendor GStreamer"
"$CC" -nostdlib -nostartfiles -o "$OUT" \
    "$BUILD/airplay_audio.o" \
    "$R/usr/lib/Scrt1.o" "$R/usr/lib/crti.o" "$R/usr/lib/crtn.o" \
    -L"$BUILD/lib" -Wl,-rpath-link,"$BUILD/lib" -Wl,--allow-shlib-undefined \
    -l:libgstapp-1.0.so.0 -l:libgstbase-1.0.so.0 -l:libgstreamer-1.0.so.0 \
    -l:libgobject-2.0.so.0 -l:libglib-2.0.so.0 -l:libgmodule-2.0.so.0 \
    -l:libgthread-2.0.so.0 -l:libffi.so.6 -l:libpcre.so.1 \
    -l:libdl.so.2 -l:libpthread.so.0 -l:librt.so.1 -l:libm.so.6 \
    -l:libc.so.6 "$R/usr/lib/libc_nonshared.a" \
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
