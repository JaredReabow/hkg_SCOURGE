#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# build_tools.sh — build the static sftp/ssh/wget helpers for the head unit.
#
# TOOLCHAIN POLICY (docs/07-packages.md): the head unit runs kernel 4.1.27
# with glibc 2.25, so a dynamically-linked binary built on a modern host dies
# on symbol versions. Everything here is a fully static musl build.
#
# scp and dbclient are NOT built here: they come from the wifi core's
# dropbearmulti applets, which the wifi package already owns. This script
# builds the pieces dropbear does not ship: the OpenSSH sftp client, the
# OpenSSH sftp-server that dropbear execs for the "sftp" subsystem, the
# static ssh transport the sftp client uses, and GNU wget.
#
# Usage:
#   sh scripts/build_tools.sh
#   sh scripts/build_tools.sh --use-existing /path/to/prebuilt-dir
#
# Environment:
#   CONTAINER_RUNTIME=docker|podman   override runtime autodetection
#   ALPINE_IMAGE=alpine:3.20          override the build image
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")     # packages/net-tools
BIN="$ROOT/bin"
WORK="$ROOT/build"
SSH_VERSION="9.7p1"
SSH_TARBALL="openssh-${SSH_VERSION}.tar.gz"
SSH_URL="https://cdn.openbsd.org/pub/OpenBSD/OpenSSH/portable/${SSH_TARBALL}"
SSH_SHA256="490426f766d82a2763fcacd8d83ea3d70798750c7bd2aff2e57dc5660f773ffd"
WGET_VERSION="1.24.5"
WGET_TARBALL="wget-${WGET_VERSION}.tar.gz"
WGET_URL="https://ftp.gnu.org/gnu/wget/${WGET_TARBALL}"
WGET_SHA256="fa2dc35bab5184ecbc46a9ef83def2aaaa3f4c9f3c97d4bd19dcb07d4da637de"

existing=""
[ "${1:-}" = "--use-existing" ] && existing="${2:?--use-existing needs a directory}"

check_static() {
    for name in sftp sftp-server ssh wget; do
        file "$1/$name" | grep -q "ELF 64-bit LSB.*executable, x86-64" || {
            echo "ERROR: $1/$name is not an x86-64 executable" >&2
            exit 1
        }
        if file "$1/$name" | grep -q "dynamically linked"; then
            echo "ERROR: $1/$name is DYNAMICALLY linked — the head unit's" >&2
            echo "  glibc 2.25 cannot run a modern dynamic build." >&2
            exit 1
        fi
        file "$1/$name" | grep -q "statically linked" || {
            echo "ERROR: $1/$name is not statically linked" >&2
            exit 1
        }
    done
    echo "static-link gate OK: $1"
}

if [ -n "$existing" ]; then
    check_static "$existing"
    mkdir -p "$BIN"
    for name in sftp sftp-server ssh wget; do
        cp -f "$existing/$name" "$BIN/$name"
        chmod 0755 "$BIN/$name"
    done
    ( cd "$BIN" && sha256sum sftp sftp-server ssh wget )
    exit 0
fi

RT="${CONTAINER_RUNTIME:-}"
if [ -z "$RT" ] && command -v podman >/dev/null 2>&1; then RT=podman; fi
if [ -z "$RT" ] && command -v docker >/dev/null 2>&1; then RT=docker; fi
if [ -z "$RT" ]; then
    echo "ERROR: no container runtime found (docker or podman)." >&2
    echo "  Install one, or pass --use-existing with a prebuilt directory." >&2
    exit 1
fi
IMAGE="${ALPINE_IMAGE:-alpine:3.20}"

mkdir -p "$WORK"
echo "== building static tools in $IMAGE ($RT)"
"$RT" run --rm -v "$WORK:/out" \
    -e SSH_VERSION="$SSH_VERSION" -e SSH_TARBALL="$SSH_TARBALL" \
    -e SSH_URL="$SSH_URL" -e SSH_SHA256="$SSH_SHA256" \
    -e WGET_VERSION="$WGET_VERSION" -e WGET_TARBALL="$WGET_TARBALL" \
    -e WGET_URL="$WGET_URL" -e WGET_SHA256="$WGET_SHA256" \
    "$IMAGE" sh -euxc '
apk add --no-cache build-base wget linux-headers openssl-dev \
    openssl-libs-static zlib-dev zlib-static
cd /out

if [ ! -f "$SSH_TARBALL" ]; then
    wget -q -O "$SSH_TARBALL" "$SSH_URL"
fi
echo "$SSH_SHA256  $SSH_TARBALL" | sha256sum -c -
rm -rf "openssh-$SSH_VERSION"
tar xzf "$SSH_TARBALL"
cd "openssh-$SSH_VERSION"
./configure --prefix=/usr --sysconfdir=/etc/ssh \
    --with-privsep-path=/var/lib/sshd --without-pam --without-shadow \
    --without-selinux --without-libedit --without-zlib \
    --with-ssl-dir=/usr --with-ldflags="-static -Wl,--build-id=none"
make -j"$(nproc)" sftp sftp-server ssh
strip sftp sftp-server ssh
cp sftp sftp-server ssh /out/

cd /out
if [ ! -f "$WGET_TARBALL" ]; then
    wget -q -O "$WGET_TARBALL" "$WGET_URL"
fi
echo "$WGET_SHA256  $WGET_TARBALL" | sha256sum -c -
rm -rf "wget-$WGET_VERSION"
tar xzf "$WGET_TARBALL"
cd "wget-$WGET_VERSION"
./configure --prefix=/usr --disable-pcre2 --disable-iri --disable-nls \
    --with-ssl=openssl --with-zlib LDFLAGS="-static -Wl,--build-id=none"
make -j"$(nproc)"
strip src/wget
cp src/wget /out/wget

cd /out
for name in sftp sftp-server ssh wget; do
    file "$name" | grep -q "statically linked" || {
        echo "ERROR: $name did not build static" >&2; exit 1; }
    file "$name" | grep -q "dynamically linked" && {
        echo "ERROR: $name is dynamic" >&2; exit 1; }
done
file sftp sftp-server ssh wget
'

mkdir -p "$BIN"
for name in sftp sftp-server ssh wget; do
    cp -f "$WORK/$name" "$BIN/$name"
    chmod 0755 "$BIN/$name"
done
check_static "$BIN"
echo "== smoke test (host-executable: x86-64 static, our own build)"
"$BIN/ssh" -V
"$BIN/wget" --version | head -2
echo "== record these hashes in packages/net-tools/bin.sha256"
( cd "$BIN" && sha256sum sftp sftp-server ssh wget )
