#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Build UxPlay 1.73.7 for the head unit: Ubuntu 16.04 / glibc 2.23 so the
# binary stays within the vendor glibc 2.25, linked dynamically against the
# vendor GStreamer 1.8.3/GLib, with static OpenSSL 1.1.1w + libplist 2.3.0.
# The head unit's vendor libdns_sd.so is loaded at runtime via dlopen, never
# linked at build time. Every source archive is fetched by pinned sha256 into
# the gitignored third_party/ tree and patched from packages/airplay/patches.
#
# Environment:
#   CONTAINER_RUNTIME=docker|podman   override runtime autodetection
#   UXPLAY_WORK_DIR=<dir>             override fetched-source/build work dir
#   UXPLAY_BUILDER_IMAGE=<name>       override builder image tag
#   UXPLAY_BASE_IMAGE=<image>         override the pinned Ubuntu 16.04 base
#   SCOURGE_ROOTFS=<dir>              vendor rootfs used for the DT_NEEDED gate
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")     # packages/airplay
REPO=$(cd "$ROOT/../.." && pwd)
OUT_DIR="$ROOT/build"
OUT="$OUT_DIR/uxplay"
PATCH="$ROOT/patches/0002-uxplay-1.73.7-vendor-build.patch"

UXPLAY_VERSION="1.73.7"
UXPLAY_COMMIT="df67c212a433cf6dda3676dd40c097900d24e645"
UXPLAY_TARBALL="UxPlay-${UXPLAY_VERSION}.tar.gz"
UXPLAY_URL="https://github.com/FDH2/UxPlay/archive/refs/tags/v${UXPLAY_VERSION}.tar.gz"
UXPLAY_SHA256="65feb8732de666a7161a9e562aa603a7f5fe0ebb890c2a30c5e1a9c85c76309f"

OPENSSL_VERSION="1.1.1w"
OPENSSL_TARBALL="openssl-${OPENSSL_VERSION}.tar.gz"
OPENSSL_URL="https://github.com/openssl/openssl/releases/download/OpenSSL_1_1_1w/${OPENSSL_TARBALL}"
OPENSSL_SHA256="cf3098950cb4d853ad95c0841f1f9c6d3dc102dccfcacd521d93925208b76ac8"

LIBPLIST_VERSION="2.3.0"
LIBPLIST_TARBALL="libplist-${LIBPLIST_VERSION}.tar.bz2"
LIBPLIST_URL="https://github.com/libimobiledevice/libplist/releases/download/${LIBPLIST_VERSION}/${LIBPLIST_TARBALL}"
LIBPLIST_SHA256="4e8580d3f39d3dfa13cefab1a13f39ea85c4b0202e9305c5c8f63818182cac61"

CMAKE_VERSION="3.16.8"
CMAKE_TARBALL="cmake-${CMAKE_VERSION}-Linux-x86_64.tar.gz"
CMAKE_URL="https://github.com/Kitware/CMake/releases/download/v${CMAKE_VERSION}/${CMAKE_TARBALL}"
CMAKE_SHA256="6b5c856158c16307692ae54ba761cfe30df7b2a131d602e83fda42a572973063"

UBUNTU_IMAGE="${UXPLAY_BASE_IMAGE:-docker.io/library/ubuntu@sha256:1f1a2d56de1d604801a9671f301190704c25d604a416f59e03c04f5c6ffee0d6}"

if [ -f "$REPO/config/paths.local.env" ]; then
    # shellcheck disable=SC1091
    . "$REPO/config/paths.local.env"
fi
THIRD_PARTY_DIR="${THIRD_PARTY_DIR:-third_party}"
case "$THIRD_PARTY_DIR" in
    /*) ;;
    *) THIRD_PARTY_DIR="$REPO/$THIRD_PARTY_DIR" ;;
esac
WORK="${UXPLAY_WORK_DIR:-$THIRD_PARTY_DIR/uxplay}"

for tool in sha256sum tar patch file readelf objdump; do
    command -v "$tool" >/dev/null 2>&1 || {
        echo "ERROR: required host tool not found: $tool" >&2
        exit 1
    }
done
[ -f "$PATCH" ] || { echo "ERROR: missing patch: $PATCH" >&2; exit 1; }
command -v curl >/dev/null 2>&1 || {
    echo "ERROR: curl is required to fetch the pinned UxPlay sources." >&2
    exit 1
}

RT="${CONTAINER_RUNTIME:-}"
if [ -z "$RT" ] && command -v podman >/dev/null 2>&1; then RT=podman; fi
if [ -z "$RT" ] && command -v docker >/dev/null 2>&1; then RT=docker; fi
if [ -z "$RT" ]; then
    echo "ERROR: no container runtime found (docker or podman)." >&2
    echo "  The UxPlay build needs the Ubuntu 16.04 glibc 2.23 toolchain." >&2
    exit 1
fi

mkdir -p "$WORK/downloads" "$WORK/src"
DL="$WORK/downloads"

fetch() {
    name="$1"
    url="$2"
    want="$3"
    dest="$DL/$name"
    if [ -f "$dest" ]; then
        got=$(sha256sum "$dest" | cut -d' ' -f1)
        if [ "$got" = "$want" ]; then
            echo "== $name already present (pinned sha256)"
            return 0
        fi
        echo "ERROR: $dest does not match the pinned sha256." >&2
        echo "  Delete it and rerun to restore the pin." >&2
        exit 1
    fi
    echo "== fetching $name"
    tmp="$dest.part"
    rm -f "$tmp"
    curl -fsSL --retry 3 -o "$tmp" "$url"
    got=$(sha256sum "$tmp" | cut -d' ' -f1)
    if [ "$got" != "$want" ]; then
        rm -f "$tmp"
        echo "ERROR: $name sha256 mismatch." >&2
        echo "  expected $want" >&2
        echo "  got      $got" >&2
        echo "  Upstream may have moved; do NOT use an unpinned source." >&2
        exit 1
    fi
    mv "$tmp" "$dest"
}

fetch "$UXPLAY_TARBALL" "$UXPLAY_URL" "$UXPLAY_SHA256"
fetch "$OPENSSL_TARBALL" "$OPENSSL_URL" "$OPENSSL_SHA256"
fetch "$LIBPLIST_TARBALL" "$LIBPLIST_URL" "$LIBPLIST_SHA256"
fetch "$CMAKE_TARBALL" "$CMAKE_URL" "$CMAKE_SHA256"

IMAGE="${UXPLAY_BUILDER_IMAGE:-localhost/scourge-uxplay-builder:1.73.7}"
if ! "$RT" image inspect "$IMAGE" >/dev/null 2>&1; then
    echo "== building pinned UxPlay builder image $IMAGE ($RT)"
    CTX="$WORK/builder-context"
    rm -rf "$CTX"
    mkdir -p "$CTX/downloads"
    for tarball in "$CMAKE_TARBALL" "$OPENSSL_TARBALL" \
                   "$LIBPLIST_TARBALL" "$UXPLAY_TARBALL"; do
        ln "$DL/$tarball" "$CTX/downloads/$tarball" 2>/dev/null \
            || cp -f "$DL/$tarball" "$CTX/downloads/$tarball"
    done
    cat > "$CTX/Containerfile" <<EOF
FROM $UBUNTU_IMAGE
ENV DEBIAN_FRONTEND=noninteractive LANG=C.UTF-8
RUN apt-get update \\
 && apt-get install -y --no-install-recommends \\
      build-essential pkg-config ca-certificates bzip2 xz-utils file binutils \\
      perl make libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev \\
      libglib2.0-dev zlib1g-dev libavahi-compat-libdnssd-dev \\
 && rm -rf /var/lib/apt/lists/*
ADD downloads/$CMAKE_TARBALL /opt/
RUN for t in cmake ctest cpack; do \\
      ln -sf "/opt/cmake-$CMAKE_VERSION-Linux-x86_64/bin/\$t" "/usr/local/bin/\$t"; \\
    done \\
 && cmake --version
ADD downloads/$OPENSSL_TARBALL /usr/src/
RUN cd /usr/src/openssl-$OPENSSL_VERSION \\
 && ./config no-shared no-tests --prefix=/opt/openssl --openssldir=/opt/openssl/ssl \\
 && make -j"\$(nproc)" \\
 && make install_sw \\
 && ls -l /opt/openssl/lib/libcrypto.a /opt/openssl/lib/libssl.a
ADD downloads/$LIBPLIST_TARBALL /usr/src/
RUN cd /usr/src/libplist-$LIBPLIST_VERSION \\
 && ./configure --prefix=/opt/libplist --enable-static --disable-shared --without-cython \\
 && make -j"\$(nproc)" \\
 && make install \\
 && ls -l /opt/libplist/lib/
EOF
    "$RT" build -t "$IMAGE" -f "$CTX/Containerfile" "$CTX"
fi

SRC="$WORK/UxPlay-$UXPLAY_VERSION"
OBJ="$WORK/obj"
rm -rf "$SRC" "$OBJ"
tar xzf "$DL/$UXPLAY_TARBALL" -C "$WORK"
[ -d "$SRC" ] || {
    echo "ERROR: expected UxPlay source directory missing: $SRC" >&2
    exit 1
}
echo "== applying the UxPlay $UXPLAY_VERSION car-build delta"
patch -d "$SRC" -p1 < "$PATCH"
mkdir -p "$OBJ"
chmod -R a+rwX "$OBJ" 2>/dev/null || true

echo "== building UxPlay $UXPLAY_VERSION (UxPlay commit $UXPLAY_COMMIT)"
"$RT" run --rm \
    -v "$SRC:/work/UxPlay-1.73.7" \
    -v "$OBJ:/work/obj" \
    "$IMAGE" sh -euxc '
        cd /work/obj
        cmake /work/UxPlay-1.73.7 \
            -DCMAKE_BUILD_TYPE=Release \
            -DNO_X11_DEPS=ON \
            -DNO_DBUS=ON \
            -DNO_MARCH_NATIVE=ON \
            -DOPENSSL_USE_STATIC_LIBS=TRUE \
            -DCMAKE_PREFIX_PATH="/opt/openssl;/opt/libplist" \
            -DCMAKE_LIBRARY_PATH="/opt/openssl/lib;/opt/libplist/lib" \
            -DCMAKE_EXE_LINKER_FLAGS="-static-libstdc++ -static-libgcc"
        make -j"$(nproc)"
    '

BIN="$OBJ/uxplay"
[ -f "$BIN" ] || { echo "ERROR: UxPlay build did not produce $BIN" >&2; exit 1; }
file "$BIN" | grep -q 'ELF 64-bit LSB.*executable, x86-64' || {
    echo "ERROR: UxPlay is not an x86-64 ELF executable" >&2
    file "$BIN" >&2
    exit 1
}
file "$BIN" | grep -q 'dynamically linked' || {
    echo "ERROR: UxPlay is not a dynamic vendor-linked executable" >&2
    file "$BIN" >&2
    exit 1
}
bad=$(objdump -T "$BIN" 2>/dev/null \
    | grep -E 'GLIBC_2\.(2[6-9]|[3-9][0-9])' || true)
if [ -n "$bad" ]; then
    echo "ERROR: UxPlay requires glibc symbols newer than the vendor glibc 2.25:" >&2
    printf '%s\n' "$bad" >&2
    exit 1
fi
for forbidden in libdns_sd.so libdbus-1 libcrypto libssl libstdc++ libgcc_s; do
    if readelf -d "$BIN" | grep -q "NEEDED.*$forbidden"; then
        echo "ERROR: UxPlay must not dynamically depend on $forbidden" >&2
        readelf -d "$BIN" >&2
        exit 1
    fi
done
ROOTFS="${SCOURGE_ROOTFS:-${IONIQ_ROOTFS:-$REPO/work/rootfs}}"
if [ -d "$ROOTFS" ]; then
    for lib in $(readelf -d "$BIN" \
        | sed -n 's/.*Shared library: \[\([^]]*\)\].*/\1/p'); do
        found=0
        for dir in lib usr/lib app/lib lib64; do
            if [ -e "$ROOTFS/$dir/$lib" ]; then
                found=1
                break
            fi
        done
        if [ "$found" != 1 ]; then
            echo "ERROR: $lib is not present in the vendor rootfs $ROOTFS" >&2
            exit 1
        fi
    done
    echo "vendor-rootfs DT_NEEDED gate OK: all dependencies exist in $ROOTFS"
fi

mkdir -p "$OUT_DIR"
cp -f "$BIN" "$OUT"
chmod 0755 "$OUT"
cp -f "$SRC/LICENSE" "$OUT_DIR/uxplay-LICENSE.txt"
chmod 0644 "$OUT_DIR/uxplay-LICENSE.txt"
echo "wrote $OUT ($(stat -c '%s' "$OUT") bytes)"
echo "sha256 $(sha256sum "$OUT" | cut -d' ' -f1)"
