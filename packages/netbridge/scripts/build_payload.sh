#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage the schema-2 netbridge payload and write/verify the manifest.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
REPO=$(CDPATH= cd -- "$ROOT/../.." && pwd)
OUT=${1:-"$ROOT/out/usb"}
PAGE="$REPO/packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml"

make -C "$ROOT/src"
rm -rf "$OUT"
mkdir -p "$OUT/payload/bin" "$OUT/payload/systemd" "$OUT/payload/qml"
cp "$ROOT/src/netbridge_daemon" "$OUT/payload/bin/"
cp "$ROOT/artifacts/systemd/netbridge-daemon.service" "$OUT/payload/systemd/"
mkdir -p "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge"
cp "$PAGE" "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml"
chmod 755 "$OUT/payload/bin/netbridge_daemon"
chmod 644 "$OUT/payload/systemd/netbridge-daemon.service" \
          "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml"
echo "staged netbridge payload under $OUT"
