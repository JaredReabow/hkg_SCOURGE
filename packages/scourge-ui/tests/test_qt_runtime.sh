#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Real Qt 6 offscreen gate for the SCOURGE five-rail overlay.
# Vendor singletons are stubs; this proves QML loads, binds and paints at
# 1920x630 and 1280x630, not stock-component fidelity.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
RUNNER=$(command -v qmltestrunner || true)
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || { echo "qmltestrunner (Qt 6) is required" >&2; exit 1; }
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-app-qt.XXXXXX")
trap 'rm -rf "$WORK"' EXIT
mkdir -p "$WORK/component"
cp -R "$HERE/tests/qt/common" "$WORK/component/common"
cp -R "$HERE/tests/qt/common" "$WORK/common"
cp -R "$HERE/tests/qt/stubs" "$WORK/stubs"
cp -R "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge" "$WORK/component/scourge"
cp "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/component/ScourgeTile.qml" "$WORK/ScourgeTile.qml"
cp "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/ScourgePage.qml" "$WORK/ScourgePage.qml"
cp "$HERE/tests/qt/tst_scourge.qml" "$WORK/"

rewrite() {
    src=$1; dst=$2; stub=$3
    sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
        -e '/^import HMIEVENTS/d' \
        -e '/^import AppHome_Enum/d' \
        -e 's|import "\.\./component/common"|import "component/common"|' \
        -e 's|import "\.\./component/scourge"|import "component/scourge"|' \
        -e "s|^import QtQuick 6.0\$|import QtQuick 6.0\\nimport \"$stub\"|" \
        -e 's|DEVICE_WIDTH|1280|g' \
        -e 's|DEVICE_HEIGHT|720|g' \
        -e 's|ConstantModel.SCREEN_WIDTH|1280|g' \
        -e 's|ConstantModel.MENU_BAR_Y|90|g' \
        -e 's|ConstantModel.FONT_SIZE_39|39|g' \
        -e 's|defineModel.home_bg_icon_n|""|g' \
        -e 's|defineModel.home_bg_icon_p|""|g' \
        "$src" > "$dst"
}

rewrite "$WORK/ScourgePage.qml" "$WORK/ScourgePage.qml.tmp" "stubs"
mv "$WORK/ScourgePage.qml.tmp" "$WORK/ScourgePage.qml"
rewrite "$WORK/ScourgeTile.qml" "$WORK/ScourgeTile.qml.tmp" "stubs"
mv "$WORK/ScourgeTile.qml.tmp" "$WORK/ScourgeTile.qml"
for f in "$WORK"/component/scourge/*.qml; do
    rewrite "$f" "$f.tmp" "../../stubs"
    mv "$f.tmp" "$f"
done
sed -i '/QML_Handler\.qmlSendEvtKey/d' "$WORK/ScourgeTile.qml"
ICON="$HERE/artifacts/assets/scourge/scourge_icon_n.png"
sed -i "s|file:///app/share/AppHomeScreen/scourge/scourge_icon_n.png|file://$ICON|" "$WORK/ScourgeTile.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
( cd "$WORK" && "$RUNNER" -input "$WORK" -o -,txt ) | tee "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"

OUT="${SCOURGE_QT_OUT:-/tmp/opencode/scourge-app}"
python3 - "$WORK" "$OUT" <<'PY'
import sys
from pathlib import Path
from PIL import Image

work = Path("/tmp/opencode")
out = Path(sys.argv[2])
out.mkdir(parents=True, exist_ok=True)
names = [
    "overview-1920", "packages-1920", "detail-1920", "plan-inline-1920",
    "plan-wifi-1920", "warnings-1920", "reauth-h1-1920", "plan-h1-1920",
    "job-success-1920", "job-success-soft-1920",
    "job-failed-1920", "job-incomplete-1920", "job-away-1920", "adoption-1920",
    "migration-1920", "layout-1920", "diagnostics-1920", "terminal-gate-1920",
    "terminal-1920", "settings-1920", "settings-rootmode-1920",
    "error-signature-1920", "driving-moving-1920",
    "driving-unknown-1920", "overview-1280", "packages-1280", "detail-1280",
    "plan-wifi-1280", "warnings-1280", "adoption-1280", "migration-1280",
    "diagnostics-1280", "terminal-gate-1280", "terminal-1280", "job-1280",
    "layout-1280", "settings-1280", "error-1280", "tile",
]
for name in names:
    src = work / (name + ".png")
    assert src.is_file(), f"missing screenshot {src}"
    im = Image.open(src).convert("RGB")
    nonblack = sum(1 for r, g, b in im.getdata() if max(r, g, b) > 8)
    assert nonblack > 500, (name, nonblack)
    im.save(out / (name + ".png"))
    print(f"PASS: {name} {im.size} nonblack={nonblack}")
PY
