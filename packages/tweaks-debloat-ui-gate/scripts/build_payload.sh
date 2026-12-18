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
install -D -m 755 "$ROOT/bin/ui-ready-gate.sh" "$OUT/payload/bin/ui-ready-gate.sh"
install -D -m 644 "$ROOT/systemd/fastboot-ui-ready.service" "$OUT/payload/systemd/fastboot-ui-ready.service"
install -D -m 644 "$ROOT/systemd/dropins/MediaBrowser.service.conf" "$OUT/payload/systemd/dropins/MediaBrowser.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/busybox-klogd.service.conf" "$OUT/payload/systemd/dropins/busybox-klogd.service.conf"
install -D -m 644 "$ROOT/systemd/dropins/busybox-syslog.service.conf" "$OUT/payload/systemd/dropins/busybox-syslog.service.conf"
install -D -m 644 "$ROOT/ui/contributions.json" "$OUT/payload/ui/contributions.json"
( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "staged tweaks-debloat-ui-gate payload under $OUT"
