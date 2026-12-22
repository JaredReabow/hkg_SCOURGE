#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, 260128
# TS3 scaffold: stage the adapter tile/page and delegates. No installer or
# shared HomeScreen patch is produced.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
OUT=${1:-"$ROOT/out/usb"}
Q="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0"
rm -rf "$OUT"
mkdir -p "$OUT/payload/qml/AppHomeScreen/qml_eco3.0"
cp -R "$Q/." "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/"
mkdir -p "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/tweaks/assets"
cp "$ROOT"/artifacts/assets/tweaks/*.png \
   "$OUT/payload/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/tweaks/assets/"
( cd "$OUT" && find payload -type f -print0 | sort -z | xargs -0 md5sum > manifest.md5 )
echo "staged host QML under $OUT (installer/manifest later)"
