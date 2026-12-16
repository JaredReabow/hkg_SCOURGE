#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 offscreen gate for the curated Networking tab host.
#
# Vendor singletons are stubs. The test proves that the host reads the
# manager's installed set, hides tabs for missing packages, ignores ids that
# are not in the static catalog, and loads only allowlisted Page.qml files.
# It does not prove vendor-Qt fidelity, a car install, or real manager policy.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/../.." && pwd)
QML="$PKG/artifacts/qml/AppHomeScreen/qml_eco3.0"
PAGE="$QML/HomeScreen/scourge-packages/networking/Page.qml"
TILE="$QML/component/scourge-packages/networking/Tile.qml"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-networking.XXXXXX")
OUT="${SCOURGE_QT_OUT:-/tmp/opencode/networking-qt}"
SERVER_PID=

cleanup() {
    if [ -n "${SERVER_PID:-}" ]; then
        kill "$SERVER_PID" 2>/dev/null || true
        wait "$SERVER_PID" 2>/dev/null || true
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT HUP INT TERM

RUNNER="${QMLTESTRUNNER:-$(command -v qmltestrunner 2>/dev/null || true)}"
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || {
    echo "qmltestrunner (Qt 6) is required; set QMLTESTRUNNER" >&2
    exit 1
}
[ -f "$PAGE" ] || { echo "missing $PAGE" >&2; exit 1; }
[ -f "$TILE" ] || { echo "missing $TILE" >&2; exit 1; }

mkdir -p \
    "$WORK/HomeScreen/scourge-packages/networking/common" \
    "$WORK/HomeScreen/scourge-packages/networking/stubs" \
    "$WORK/HomeScreen/scourge-packages/airplay" \
    "$WORK/HomeScreen/scourge-packages/wifi" \
    "$WORK/HomeScreen/scourge-packages/networking-ssh" \
    "$WORK/HomeScreen/scourge-packages/netbridge" \
    "$WORK/component/scourge-packages/networking/common" \
    "$WORK/component/scourge-packages/networking/assets" \
    "$OUT"

cp "$PKG/artifacts/assets/networking/networking_icon_n.png" \
    "$WORK/component/scourge-packages/networking/assets/networking_icon_n.png"
cp "$HERE/support/common/QText.qml" \
    "$WORK/HomeScreen/scourge-packages/networking/common/"
cp "$HERE/support/common/Q_ThemeImage.qml" \
    "$WORK/HomeScreen/scourge-packages/networking/common/"
cp "$HERE/support/common/Q_ThemeImage.qml" \
    "$WORK/component/scourge-packages/networking/common/"
cp "$HERE/support/common/QText.qml" \
    "$WORK/component/scourge-packages/networking/common/"
cp "$HERE/support/stubs/AppHomeModel.qml" \
    "$WORK/HomeScreen/scourge-packages/networking/stubs/"
cp "$HERE/support/stubs/qmldir" \
    "$WORK/HomeScreen/scourge-packages/networking/stubs/"
cp "$HERE/fixtures/airplay/Page.qml" \
    "$WORK/HomeScreen/scourge-packages/airplay/Page.qml"
cp "$HERE/fixtures/wifi/Page.qml" \
    "$WORK/HomeScreen/scourge-packages/wifi/Page.qml"
cp "$HERE/fixtures/networking-ssh/Page.qml" \
    "$WORK/HomeScreen/scourge-packages/networking-ssh/Page.qml"
cp "$HERE/fixtures/netbridge/Page.qml" \
    "$WORK/HomeScreen/scourge-packages/netbridge/Page.qml"

# Rewrite the vendor imports for the Qt 6 host fixture. The relative Loader
# path ("../<page>/Page.qml") is deliberately preserved: it is the same path
# the installed image uses under .../HomeScreen/scourge-packages/.
sed -e 's|import QtQuick 2.2|import QtQuick 6.0|' \
    -e '/^import HMIEVENTS/d' \
    -e 's|import "\.\./\.\./\.\./component/common"|import "common"|' \
    -e 's|^import QtQuick 6.0$|import QtQuick 6.0\nimport "stubs"|' \
    "$PAGE" > "$WORK/HomeScreen/scourge-packages/networking/NetworkingPage.qml"
sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
    -e '/^import HMIEVENTS/d' \
    -e 's|import "\.\./\.\./common"|import "common"|' \
    "$TILE" > "$WORK/component/scourge-packages/networking/NetworkingTile.qml"

! grep -q 'import QtQuick 2' \
    "$WORK/HomeScreen/scourge-packages/networking/NetworkingPage.qml"
! grep -q 'import QtQuick 2' \
    "$WORK/component/scourge-packages/networking/NetworkingTile.qml"

python3 "$HERE/manager_stub.py" --port-file "$WORK/manager.url" \
    >"$WORK/manager.log" 2>&1 &
SERVER_PID=$!

waited=0
while [ ! -s "$WORK/manager.url" ]; do
    waited=$((waited + 1))
    if [ "$waited" -ge 100 ]; then
        cat "$WORK/manager.log" >&2
        echo "manager stub did not start" >&2
        exit 1
    fi
    sleep 0.1
done
BASE=$(tr -d '\n' < "$WORK/manager.url")

sed -e "s|@PACKAGES_BASE@|$BASE|g" \
    -e "s|@OUT_DIR@|$OUT|g" \
    "$HERE/tst_networking.qml" > "$WORK/tst_networking.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software

if ! ( cd "$WORK" && "$RUNNER" -input "$WORK/tst_networking.qml" \
        -o -,txt > "$WORK/runner.txt" 2>&1 ); then
    cat "$WORK/runner.txt" >&2
    echo "qmltestrunner failed" >&2
    exit 1
fi
cat "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"

python3 - "$OUT" <<'PY'
import sys
from pathlib import Path
from PIL import Image

out = Path(sys.argv[1])
for name in (
    "networking-tabs.png",
    "networking-all-tabs.png",
    "networking-wifi-sections.png",
    "networking-empty.png",
    "networking-unavailable.png",
    "networking-netbridge.png",
    "networking-tile.png",
):
    path = out / name
    assert path.is_file(), f"missing {path}"
    image = Image.open(path).convert("RGB")
    nonblack = sum(1 for r, g, b in image.getdata() if max(r, g, b) > 8)
    assert nonblack > 500, (name, nonblack)
    print(f"PASS: {name} {image.size} nonblack={nonblack}")
PY

echo "PASS: curated Networking tab host (offscreen)"
