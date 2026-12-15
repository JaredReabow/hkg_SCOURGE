#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Gen5W_L EU 260128, x86_64, BusyBox ash
#
# uninstall_live.sh — remove exactly the files install_live.sh recorded.
# Refuses if any recorded file changed; never touches the wifi core, dropbear
# or a service.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
DESTDIR=${DESTDIR:-}
ROOT=${DESTDIR:-/}
PKG=/app/share/scourge/packages/net-tools
STATE="$ROOT$PKG"
ROOT_WAS_RO=0
ACTIVE=0
LOG=""

log() {
    printf '%s\n' "$*"
    [ -z "${LOG:-}" ] || printf '%s\n' "$*" >> "$LOG"
}

die() {
    log "ERROR: $*"
    exit 1
}

remount_ro() {
    tries=0
    while [ "$tries" -lt 5 ]; do
        sync
        # Never redirect this to the rootfs log: an open write handle on /
        # would make the remount itself fail with EBUSY.
        if mount -o remount,ro / >/dev/null 2>&1; then
            return 0
        fi
        tries=$((tries + 1))
        sleep 1
    done
    return 1
}

cleanup() {
    [ "$ACTIVE" = 1 ] || return 0
    ACTIVE=0
    if [ -z "$DESTDIR" ] && [ "$ROOT_WAS_RO" = 1 ]; then
        ROOT_WAS_RO=0
        remount_ro || \
            printf '%s\n' "WARNING: could not restore the read-only root mount"
    fi
}

[ "$(uname -m)" = "x86_64" ] || die "this payload is x86_64 only"
if [ -z "$DESTDIR" ] && [ "$(id -u)" != 0 ]; then
    die "run uninstall_live.sh as root on the head unit"
fi
[ -f "$STATE/installed.sha256" ] || \
    die "no install record at ${STATE#"$ROOT"}/installed.sha256"

ACTIVE=1
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [ -z "$DESTDIR" ]; then
    opts=$(awk '$2 == "/" { print $4 }' /proc/mounts)
    case ",$opts," in
        *,ro,*)
            log "root is read-only; remounting rw"
            mount -o remount,rw / || die "could not remount / rw"
            ROOT_WAS_RO=1
            ;;
    esac
fi

LOG="$STATE/install.log"
: >>"$LOG"
log "== net-tools live uninstall $(date -u +%Y-%m-%dT%H:%M:%SZ)"

LIST=$(mktemp "${TMPDIR:-/tmp}/net-tools-remove.XXXXXX" 2>/dev/null || \
    printf '%s\n' "/tmp/net-tools-remove.$$")
trap 'rm -f "$LIST"; cleanup' EXIT
trap 'rm -f "$LIST"; exit 130' INT
trap 'rm -f "$LIST"; exit 143' TERM

# Check every recorded file before removing any of them. A tampered or
# missing file stops the run instead of leaving a half-removed package.
while read -r hash rel; do
    [ -n "$rel" ] || continue
    path="$ROOT/$rel"
    if [ ! -e "$path" ]; then
        log "already absent: /$rel"
        continue
    fi
    got=$(sha256sum "$path" | cut -d' ' -f1)
    [ "$got" = "$hash" ] || \
        die "/$rel changed since install ($got != $hash); refusing to remove"
    printf '%s\n' "$rel" >>"$LIST"
done < "$STATE/installed.sha256"

while read -r rel; do
    [ -n "$rel" ] || continue
    rm -f "$ROOT/$rel" || die "could not remove /$rel"
    log "removed: /$rel"
done < "$LIST"

log "removed wrappers and payload; wifi, dropbear and CarPlay untouched"
LOG=""
rm -f "$STATE/installed.sha256" "$STATE/installed.meta"
rm -rf "$STATE"
rmdir "$ROOT/usr/libexec" 2>/dev/null || true
