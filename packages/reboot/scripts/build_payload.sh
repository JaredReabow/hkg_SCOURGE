#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, 260128
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
OUT=${1:-"$ROOT/out/usb"}
make -C "$ROOT/src"
rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd" "$OUT/payload/qml" "$OUT/payload/assets/reboot"
cp "$ROOT/src/reboot_daemon" "$OUT/payload/bin/"
cp "$ROOT/artifacts/systemd/reboot-daemon.service" "$OUT/payload/systemd/"
cp -R "$ROOT/artifacts/qml/." "$OUT/payload/qml/"
cp "$ROOT"/artifacts/assets/reboot/*.png "$OUT/payload/assets/reboot/"
chmod 755 "$OUT/payload/bin/reboot_daemon"
( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "staged reboot payload under $OUT (installer/manifest later)"
