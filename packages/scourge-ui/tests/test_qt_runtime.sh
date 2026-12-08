#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Real Qt 6 offscreen runtime/render gate for the SCOURGE tile and page.
# Vendor singletons are stubs; this proves QML loads, binds and paints, not
# stock-component fidelity.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
RUNNER=$(command -v qmltestrunner || true)
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || { echo "qmltestrunner (Qt 6) is required" >&2; exit 1; }
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-qt.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK"
cp -R "$HERE/tests/qt/common" "$WORK/"
cp -R "$HERE/tests/qt/stubs" "$WORK/"
cp "$HERE/tests/qt/tst_scourge.qml" "$WORK/"

rewrite() {
    src=$1; dst=$2
    sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
        -e '/^import HMIEVENTS/d' \
        -e '/^import AppHome_Enum/d' \
        -e 's|import "\.\./component/common"|import "common"|' \
        -e 's|^import QtQuick 6.0$|import QtQuick 6.0\nimport "stubs"|' \
        -e 's|DEVICE_WIDTH|1280|g' \
        -e 's|DEVICE_HEIGHT|720|g' \
        -e 's|ConstantModel.SCREEN_WIDTH|1280|g' \
        -e 's|ConstantModel.MENU_BAR_Y|90|g' \
        -e 's|ConstantModel.FONT_SIZE_39|39|g' \
        -e 's|defineModel.home_bg_icon_n|""|g' \
        -e 's|defineModel.home_bg_icon_p|""|g' \
        "$src" > "$dst"
}
rewrite "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/ScourgePage.qml" "$WORK/ScourgePage.qml"
rewrite "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/component/ScourgeTile.qml" "$WORK/ScourgeTile.qml"
# The tile's beep helper is vendor-only; drop the call for the runtime fixture.
sed -i '/QML_Handler\.qmlSendEvtKey/d' "$WORK/ScourgeTile.qml"
ICON="$HERE/artifacts/assets/scourge/scourge_icon_n.png"
sed -i "s|file:///app/share/AppHomeScreen/scourge/scourge_icon_n.png|file://$ICON|" "$WORK/ScourgeTile.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
( cd "$WORK" && "$RUNNER" -input "$WORK" -o -,txt ) | tee "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"

OUT="${SCOURGE_QT_OUT:-/tmp/opencode/scourge-screenshots}"
python3 - "$WORK" "$OUT" <<'PY'
import sys
from pathlib import Path
from PIL import Image
work, out = Path("/tmp/opencode"), Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
mapping = {
    "scourge-page-packages.png": "packages.png",
    "scourge-page-logs.png": "logs.png",
    "scourge-page-settings.png": "settings.png",
    "scourge-page-terminal.png": "terminal.png",
    "scourge-page-park-popup.png": "parked-popup.png",
    "scourge-tile.png": "tile.png",
}
for name, friendly in mapping.items():
    src = work / name
    assert src.is_file(), f"missing {src}"
    im = Image.open(src).convert("RGB")
    pixels = im.getdata()
    nonblack = sum(1 for r, g, b in pixels if max(r, g, b) > 8)
    assert nonblack > 500, (name, nonblack)
    im.save(out / friendly)
    print(f"PASS: {friendly} {im.size} nonblack={nonblack}")
PY
