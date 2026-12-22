#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: AppHomeScreen eco3.0, Gen5W_L EU 260128
# Build the SCOURGE UI overlay. With SCOURGE_STOCK_QML set, patch that stock
# Advanced QML and its sibling HomeScreen/main.qml (override the latter with
# SCOURGE_STOCK_MAIN_QML); without it, stage the components/assets only.
#
# Usage: sh scripts/build_overlay.sh [OUT_DIR]
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
OUT="${1:-$HERE/out/qml_eco3.0}"
mkdir -p "$OUT"
python3 "$HERE/scripts/make_icons.py"
cp -R "$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/." "$OUT/"
ASSET_DIR="$(dirname "$OUT")/scourge"
mkdir -p "$ASSET_DIR"
cp "$HERE/artifacts/assets/scourge/"*.png "$ASSET_DIR/"

if [ -n "${SCOURGE_STOCK_QML:-}" ]; then
    [ -f "$SCOURGE_STOCK_QML" ] || {
        echo "ERROR: SCOURGE_STOCK_QML is not a file: $SCOURGE_STOCK_QML" >&2
        exit 1
    }
    python3 "$HERE/scripts/patch_advanced.py" "$SCOURGE_STOCK_QML" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
    python3 "$HERE/scripts/patch_adapter.py" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
    python3 "$HERE/scripts/patch_altui.py" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
    STOCK_MAIN="${SCOURGE_STOCK_MAIN_QML:-$(dirname "$SCOURGE_STOCK_QML")/main.qml}"
    [ -f "$STOCK_MAIN" ] || {
        echo "ERROR: stock HomeScreen/main.qml not found: $STOCK_MAIN" >&2
        echo "  set SCOURGE_STOCK_MAIN_QML to the stock main.qml path" >&2
        exit 1
    }
    python3 "$HERE/scripts/patch_main.py" "$STOCK_MAIN" \
        "$OUT/HomeScreen/main.qml"
    python3 "$HERE/scripts/check_adapter_patch.py" \
        "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
        "$OUT/component/scourge-adapter"
    python3 - "$OUT/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" "$HERE/../common" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[2])
import check_layout
check_layout.check(Path(sys.argv[1]).read_text(), required=("scourge",))
PY
else
    echo "note: SCOURGE_STOCK_QML not set; components/assets staged without the patched Advanced QML"
fi
echo "SCOURGE UI overlay: $OUT"
