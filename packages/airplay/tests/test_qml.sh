#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline QML gate: patch the synthetic Advanced fixture and run the vendor
# Qt 5.4 qmllint over the new files. The real OEM QML is not committed.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
REPO=$(cd "$ROOT/../.." && pwd)
R=${SCOURGE_ROOTFS:-${IONIQ_ROOTFS:-$REPO/work/rootfs}}
QMLLINT="$R/usr/bin/qt5/qmllint"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/airplay-qml-test.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

[ -x "$QMLLINT" ] || {
    echo "vendor qmllint not found at $QMLLINT; skipping QML gate" >&2
    exit 0
}
sh "$ROOT/scripts/patch_advanced.sh" \
    "$ROOT/tests/fixtures/QHMI_HomeScreenMain_Advanced.qml" "$TMP/patched.qml" >/dev/null

# The package-platform surface ships its own icon pair next to Tile.qml.
for asset in airplay_icon_n.png airplay_icon_d.png; do
    [ -f "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/assets/$asset" ] || {
        echo "missing package-platform asset: $asset" >&2
        exit 1
    }
done

for file in \
    "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/AirPlayPage.qml" \
    "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/AirPlayTile.qml" \
    "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml" \
    "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml" \
    "$TMP/patched.qml"; do
    LD_LIBRARY_PATH="$R/lib:$R/usr/lib:$R/app/lib" \
        "$R/lib/ld-2.25.so" "$QMLLINT" "$file" > "$TMP/out" 2>&1 || {
        cat "$TMP/out" >&2
        echo "qmllint failed: $file" >&2
        exit 1
    }
done
echo "airplay QML gate: PASS"
