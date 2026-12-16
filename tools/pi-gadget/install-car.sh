#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# install-car.sh - install the head-unit-side Pi routing service.
#
# Run as root on the head unit from a copied tools/pi-gadget directory:
#   sudo sh install-car.sh [--uninstall] [--dry-run]
#
# The script lives on persistent /rw_data; the systemd unit is installed into
# the ro rootfs under an explicit minimal rw remount and restored afterward.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
SCRIPT_DIR=/rw_data/pi-gadget
SCRIPT_DST=$SCRIPT_DIR/opi-car-net
UNIT_NAME=opi-car-net.service
UNIT_DST=/etc/systemd/system/$UNIT_NAME
WANTS=/etc/systemd/system/multi-user.target.wants/$UNIT_NAME
DRY_RUN=0
UNINSTALL=0

usage() {
    echo "usage: $0 [--uninstall] [--dry-run]" >&2
}

while [ $# -gt 0 ]; do
    case "$1" in
        --uninstall) UNINSTALL=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage; exit 2 ;;
    esac
done

if [ "$DRY_RUN" -eq 0 ] && [ "$(id -u)" -ne 0 ]; then
    echo "install-car.sh: must run as root on the head unit" >&2
    exit 1
fi

run() {
    if [ "$DRY_RUN" -eq 1 ]; then
        printf 'would run: %s\n' "$*"
    else
        "$@"
    fi
}

root_is_ro() {
    mount 2>/dev/null | grep ' on / ' | grep -q '(ro,'
}

ROOT_REMOUNTED=0
restore_root_ro() {
    if [ "$ROOT_REMOUNTED" = 1 ]; then
        tries=0
        while [ "$tries" -lt 5 ]; do
            sync
            if mount -o remount,ro / >/dev/null 2>&1; then
                ROOT_REMOUNTED=0
                return 0
            fi
            tries=$((tries + 1))
            sleep 1
        done
        printf '%s\n' "install-car.sh: WARNING: could not restore the read-only root mount" >&2
        return 1
    fi
    return 0
}

if [ "$UNINSTALL" -eq 1 ]; then
    # stop works on a read-only root; disable/unlink happens after remount rw.
    run systemctl stop "$UNIT_NAME" 2>/dev/null || true
    if [ "$DRY_RUN" -eq 0 ] && [ -x "$SCRIPT_DST" ]; then
        "$SCRIPT_DST" restore || true
    fi
    if [ "$DRY_RUN" -eq 0 ] && root_is_ro; then
        if ! mount -o remount,rw / >/dev/null 2>&1; then
            echo "install-car.sh: cannot remount / rw" >&2
            exit 1
        fi
        ROOT_REMOUNTED=1
        trap 'rc=$?; restore_root_ro || true; exit $rc' EXIT
    fi
    run rm -f "$WANTS" "$UNIT_DST"
    if [ "$DRY_RUN" -eq 0 ]; then
        restore_root_ro || true
        systemctl daemon-reload
    fi
    echo "opi-car-net: uninstalled (script left at $SCRIPT_DST)"
    exit 0
fi

run mkdir -p "$SCRIPT_DIR"
if [ "$DRY_RUN" -eq 1 ]; then
    echo "would install $SCRIPT_DST"
else
    install -m 0755 "$HERE/opi-car-net" "$SCRIPT_DST"
fi

if [ "$DRY_RUN" -eq 0 ] && root_is_ro; then
    if ! mount -o remount,rw / >/dev/null 2>&1; then
        echo "install-car.sh: cannot remount / rw" >&2
        exit 1
    fi
    ROOT_REMOUNTED=1
    trap 'rc=$?; restore_root_ro || true; exit $rc' EXIT
fi
if [ "$DRY_RUN" -eq 1 ]; then
    echo "would install $UNIT_DST"
else
    if [ -e "$UNIT_DST" ]; then
        mkdir -p "$SCRIPT_DIR/backup"
        cp -a "$UNIT_DST" "$SCRIPT_DIR/backup/$UNIT_NAME.$(date -u +%Y%m%dT%H%M%SZ)"
    fi
    install -m 0644 "$HERE/car-systemd/$UNIT_NAME" "$UNIT_DST"
    mkdir -p "$(dirname "$WANTS")"
    ln -sf "/etc/systemd/system/$UNIT_NAME" "$WANTS"
    sync
fi
if [ "$DRY_RUN" -eq 0 ]; then
    restore_root_ro || true
    systemctl daemon-reload
    systemctl enable "$UNIT_NAME" >/dev/null 2>&1
    systemctl restart "$UNIT_NAME"
    sleep 1
    systemctl is-active "$UNIT_NAME"
fi
