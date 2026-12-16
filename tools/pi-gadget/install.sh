#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# install.sh - provision the Orange Pi Zero 2W USB gadget and recovery helpers.
#
# Run as root on the Orange Pi from a checkout/copy of tools/pi-gadget:
#   sudo sh install.sh [--force-config] [--activate]
#
# Existing files are backed up under /var/backups/opi-gadget/<UTC stamp>/.
# Without --force-config, existing config files are left in place and the
# repo versions are installed as <path>.dist for inspection.
set -eu

PATH="$PATH:/usr/sbin:/sbin"
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=/
FORCE_CONFIG=0
ACTIVATE=0
DRY_RUN=0
STAMP=$(date -u +%Y%m%dT%H%M%SZ)

usage() {
    echo "usage: $0 [--root DIR] [--force-config] [--activate] [--dry-run]" >&2
}

while [ $# -gt 0 ]; do
    case "$1" in
        --root) [ $# -ge 2 ] || { usage; exit 2; }; ROOT=$2; shift 2 ;;
        --force-config) FORCE_CONFIG=1; shift ;;
        --activate) ACTIVATE=1; shift ;;
        --dry-run) DRY_RUN=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) usage; exit 2 ;;
    esac
done

if [ "$ROOT" = "/" ]; then
    PREFIX=
else
    PREFIX=${ROOT%/}
fi
BACKUP="$PREFIX/var/backups/opi-gadget/$STAMP"

say() { printf '%s\n' "$*"; }

if [ -z "$PREFIX" ] && [ "$DRY_RUN" -eq 0 ] && [ "$(id -u)" -ne 0 ]; then
    echo "install.sh: run as root on the Orange Pi (or use --root/--dry-run for staging)" >&2
    exit 1
fi

if [ -z "$PREFIX" ] && [ "$DRY_RUN" -eq 0 ]; then
    for tool in mkfs.exfat sfdisk losetup mount umount; do
        if ! command -v "$tool" >/dev/null 2>&1; then
            echo "install.sh: missing required tool: $tool (install exfatprogs)" >&2
            exit 1
        fi
    done
fi

backup_dest() {
    rel=$1
    if [ ! -e "$PREFIX$rel" ]; then
        return 0
    fi
    mkdir -p "$BACKUP$(dirname "$rel")"
    cp -a "$PREFIX$rel" "$BACKUP$rel"
    say "backed up $rel -> $BACKUP$rel"
}

install_generated() {
    src=$1
    rel=$2
    mode=$3
    dest="$PREFIX$rel"
    if [ "$DRY_RUN" -eq 1 ]; then
        say "would install $rel (mode $mode)"
        return 0
    fi
    if [ -e "$dest" ] && cmp -s "$src" "$dest"; then
        chmod "$mode" "$dest"
        return 0
    fi
    backup_dest "$rel"
    mkdir -p "$(dirname "$dest")"
    install -m "$mode" "$src" "$dest"
}

install_config() {
    src=$1
    rel=$2
    dest="$PREFIX$rel"
    if [ "$DRY_RUN" -eq 1 ]; then
        say "would install config $rel (force=$FORCE_CONFIG)"
        return 0
    fi
    if [ -e "$dest" ] && cmp -s "$src" "$dest"; then
        return 0
    fi
    if [ -e "$dest" ] && [ "$FORCE_CONFIG" -ne 1 ]; then
        install -m 0644 "$src" "$dest.dist"
        say "kept existing $rel; wrote $rel.dist (use --force-config to replace)"
        return 0
    fi
    if [ -e "$dest" ]; then
        backup_dest "$rel"
    fi
    mkdir -p "$(dirname "$dest")"
    install -m 0644 "$src" "$dest"
}

install_script() {
    install_generated "$HERE/$1" "/usr/local/sbin/$2" 0755
}

# Gadget and network helper scripts.
install_script opi-usb-gadget opi-usb-gadget
install_script opi-usb-mode opi-usb-mode
install_script opi-usb-net opi-usb-net
install_script opi-status opi-status
install_script opi_recovery.py opi-recovery

# Configuration files.
install_config "$HERE/opi-usb-gadget.conf" /etc/opi-usb-gadget.conf
install_config "$HERE/opi-usb-net.conf" /etc/opi-usb-net.conf
install_config "$HERE/nftables-opi-nat.conf" /etc/nftables-opi-nat.conf
install_config "$HERE/dnsmasq-opi-usb.conf" /etc/dnsmasq.d/opi-usb.conf
install_config "$HERE/90-opi.conf" /etc/sysctl.d/90-opi.conf
install_config "$HERE/network/20-opi-usb0.network" /etc/systemd/network/20-opi-usb0.network
install_config "$HERE/network/40-opi-wlan0.network" /etc/systemd/network/40-opi-wlan0.network
install_config "$HERE/network/20-opi-usb0.network" /etc/opi-usb-net/nat/20-opi-usb0.network
install_config "$HERE/network/bridge/10-opi-br0.netdev" /etc/opi-usb-net/bridge/10-opi-br0.netdev
install_config "$HERE/network/bridge/20-opi-br0.network" /etc/opi-usb-net/bridge/20-opi-br0.network
install_config "$HERE/network/bridge/30-opi-uplink.network.in" /etc/opi-usb-net/bridge/30-opi-uplink.network.in
install_config "$HERE/network/bridge/30-opi-usb0.network" /etc/opi-usb-net/bridge/30-opi-usb0.network

# Systemd units.
for unit in opi-usb-gadget.service opi-usb-net-auto.service opi-usb-net-auto.timer; do
    install_generated "$HERE/systemd/$unit" "/etc/systemd/system/$unit" 0644
done

if [ "$DRY_RUN" -eq 0 ]; then
    if [ -z "$PREFIX" ]; then
        /usr/local/sbin/opi-recovery ensure-empty || exit 1
        systemctl daemon-reload
        systemctl enable opi-usb-gadget.service opi-usb-net-auto.service \
            opi-usb-net-auto.timer dnsmasq.service
        if [ "$ACTIVATE" -eq 1 ]; then
            systemctl restart opi-usb-gadget.service
            systemctl start opi-usb-net-auto.service || true
            say "activated opi-usb-gadget.service"
        else
            say "installed; gadget not restarted (run with --activate or restart opi-usb-gadget.service)"
        fi
    fi
fi
