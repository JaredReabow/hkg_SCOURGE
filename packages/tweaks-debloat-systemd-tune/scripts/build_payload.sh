#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT=${1:-"$ROOT/out/usb"}
case "$OUT" in
    "$ROOT"/out/*) ;;
    *) echo "refusing unsafe output path: $OUT" >&2; exit 1 ;;
esac
rm -rf "$OUT"
mkdir -p "$OUT/payload"
install -D -m 755 "$ROOT/bin/debloat-apply.sh" "$OUT/payload/bin/debloat-apply.sh"
install -D -m 755 "$ROOT/config/system-generators-noop.sh" "$OUT/payload/config/system-generators-noop.sh"
install -D -m 644 "$ROOT/systemd/dropins/ApplicationLauncher.service.conf" "$OUT/payload/systemd/dropins/ApplicationLauncher.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/Dbuslaunch.service.conf" "$OUT/payload/systemd/dropins/Dbuslaunch.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/dbus-com.lge.car.micom.service.conf" "$OUT/payload/systemd/dropins/dbus-com.lge.car.micom.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/dbus.service.conf" "$OUT/payload/systemd/dropins/dbus.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/dlt-system.service.conf" "$OUT/payload/systemd/dropins/dlt-system.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/dlt.service.conf" "$OUT/payload/systemd/dropins/dlt.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/pas-daemon.service.conf" "$OUT/payload/systemd/dropins/pas-daemon.service.conf"
install -D -m 644 "$ROOT/ui/contributions.json" "$OUT/payload/ui/contributions.json"
( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "staged tweaks-debloat-systemd-tune payload under $OUT"
