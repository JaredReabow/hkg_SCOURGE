#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Read-only AirPlay diagnostics. Writes airplay_diag.txt to the stick root;
# falls back to /rw_data/airplay/diag.txt if the stick is not writable.
set -u
PATH="${AIRPLAY_PATH:-/bin:/sbin:/usr/bin:/usr/sbin}"
USB_DIR="${USB_DIR:-/media/usb}"
RW_DIR="${AIRPLAY_RW_DIR:-/rw_data/airplay}"
OUT="$USB_DIR/airplay_diag.txt"
mkdir -p "$RW_DIR" 2>/dev/null
[ -w "$USB_DIR" ] || OUT="$RW_DIR/diag.txt"
: > "$OUT"

section() { echo "===== $* =====" >> "$OUT"; }
run() { "$@" >> "$OUT" 2>&1; }

section "system"
run uname -a
run cat /etc/os-release
run ldd --version
section "packages"
run systemctl status airplay-receiver.service --no-pager
run systemctl status carplay_mdnsd.service --no-pager
section "processes"
run ps w
section "gstreamer"
run gst-inspect-1.0 --version
for element in mfxdecode mfxsink fdsrc h264parse h265parse aacparse avdec_aac avdec_alac alsasink audiotestsrc; do
    section "gst-inspect $element"
    gst-inspect-1.0 "$element" >> "$OUT" 2>&1
done
section "gst plugins"
run ls -l /usr/lib/gstreamer-1.0
section "alsa"
run cat /proc/asound/cards
run aplay -l
run ls -l /dev/snd
run cat /etc/asound.conf
section "network"
run ip -4 addr
run ip route
section "mdns"
run ls -l /var/run/mdnsd
run ps w
section "ivi"
run ls -l /app/lib/libivi-window-manager-api.so.1
run tail -80 /tmp/WindowManager.log
section "airplay status"
if command -v curl >/dev/null 2>&1; then
    run curl -sS --max-time 3 http://127.0.0.1:8096/status
fi
run cat "$RW_DIR/status.json"
section "labels"
run getfattr -d "$RW_DIR/bin/airplay-receiver"
run getfattr -d "$RW_DIR/bin/airplay-helper"
section "logs"
run tail -120 "$RW_DIR/receiver.log"
run tail -60 "$RW_DIR/logs/mdns.log"
run tail -60 "$RW_DIR/logs/video-gst.log"
run tail -60 "$RW_DIR/logs/audio-gst.log"
run tail -60 "$RW_DIR/logs/helper.log"
echo "wrote $OUT"
