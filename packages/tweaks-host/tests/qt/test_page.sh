#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 offscreen gate for the Tweaks settings page.
#
# The shipped page, row, delegates and the package-local QVerticalButton /
# Q_StraightScrollBar_Opt run against first-party stubs for the stock
# QText/Q_ThemeImage/QHMI_ToggleButton components, the HomeThemeHelper/
# AppHomeModel/QML_Handler singletons and a loopback fixture serving the
# shipped ui/contributions.json descriptors.
# QML property names and type names must be lower-case, so ConstantModel
# tokens, defineModel keys and the HMIEVENTS beep id are mapped by
# prepare_qml.py; an un-mapped token stops the run. This proves the page
# contract, not vendor Qt 5.4, the manager, the bridge or a car install.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/../.." && pwd)
ROOT=$(CDPATH= cd -- "$PKG/../.." && pwd)
SRC="$PKG/artifacts/qml/AppHomeScreen/qml_eco3.0"
OUT="${SCOURGE_TWEAKS_QT_OUT:-/tmp/opencode/tweaks-redesign}"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/tweaks-qt.XXXXXX")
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
for f in \
    HomeScreen/scourge-packages/tweaks/Page.qml \
    component/scourge-packages/tweaks/ControlRow.qml \
    component/scourge-packages/tweaks/Tile.qml; do
    [ -f "$SRC/$f" ] || { echo "missing $SRC/$f" >&2; exit 1; }
done

mkdir -p "$OUT"
python3 "$HERE/prepare_qml.py" --source "$SRC" --work "$WORK/qml" \
    --support "$HERE/support" --assets "$PKG/artifacts/assets/tweaks"

python3 "$HERE/fixture_server.py" --port-file "$WORK/base.url" \
    --descriptors \
        "$ROOT/packages/tweaks-night-mode/ui/contributions.json" \
        "$ROOT/packages/tweaks-deep-red/ui/contributions.json" \
        "$ROOT/packages/tweaks-disclaimer/ui/contributions.json" \
        "$ROOT/packages/tweaks-auto-dst/ui/contributions.json" \
        "$ROOT/packages/tweaks-ota-block/ui/contributions.json" \
    --zones "$ROOT/packages/tweaks-auto-dst/ui/zones.json" \
    --dlt-descriptor "$ROOT/packages/tweaks-dlt/ui/contributions.json" \
    >"$WORK/server.log" 2>&1 &
SERVER_PID=$!

waited=0
while [ ! -s "$WORK/base.url" ]; do
    waited=$((waited + 1))
    if [ "$waited" -ge 100 ]; then
        cat "$WORK/server.log" >&2
        echo "fixture server did not start" >&2
        exit 1
    fi
    sleep 0.1
done
BASE=$(tr -d '\n' < "$WORK/base.url")

for WIDTH in 1280 1920; do
    DEST="$OUT/$WIDTH"
    mkdir -p "$DEST"
    sed -e "s|@WIDTH@|$WIDTH|g" \
        -e "s|@BASE_URL@|$BASE|g" \
        -e "s|@OUT_DIR@|$DEST|g" \
        "$HERE/tst_page.qml" > "$WORK/qml/tst_page.qml"

    if ! ( cd "$WORK/qml" && \
        QT_QPA_PLATFORM=offscreen \
        QT_QUICK_BACKEND=software \
        QSG_RHI_BACKEND=software \
        QML2_IMPORT_PATH="$WORK/qml/imports" \
        "$RUNNER" -input "$WORK/qml/tst_page.qml" -o -,txt ) \
        >"$WORK/run-$WIDTH.txt" 2>"$WORK/warn-$WIDTH.txt"; then
        cat "$WORK/run-$WIDTH.txt" >&2
        cat "$WORK/warn-$WIDTH.txt" >&2
        echo "qmltestrunner failed at $WIDTH" >&2
        exit 1
    fi
    cat "$WORK/run-$WIDTH.txt"
    grep -q 'Totals:.*0 failed' "$WORK/run-$WIDTH.txt"

    if grep -Eq 'QWARN|Cannot assign|TypeError|ReferenceError|Unable to assign|Cannot read property|is not defined|Cannot open' \
        "$WORK/warn-$WIDTH.txt" "$WORK/run-$WIDTH.txt"; then
        echo "QML warning(s) at $WIDTH:" >&2
        grep -En 'QWARN|Cannot assign|TypeError|ReferenceError|Unable to assign|Cannot read property|is not defined|Cannot open' \
            "$WORK/warn-$WIDTH.txt" "$WORK/run-$WIDTH.txt" >&2
        exit 1
    fi

    python3 - "$DEST" "$WIDTH" <<'PY'
import sys
from pathlib import Path
from PIL import Image

out = Path(sys.argv[1])
width = int(sys.argv[2])
expected = {"page.png": (width, 630), "page-bottom.png": (width, 630),
            "tile.png": (306, 249),
            "loading.png": (width, 630), "empty.png": (width, 630),
            "error.png": (width, 630), "unavailable.png": (width, 630),
            "slider.png": (width, 630), "picker.png": (width, 630),
            "confirm.png": (width, 630), "confirm-danger.png": (width, 630),
            "dependency.png": (width, 630), "row-error.png": (width, 630),
            "page-night.png": (width, 630), "localized.png": (width, 630),
            "confirm-long.png": (width, 630),
            "timezone-long.png": (width, 630), "unknown.png": (width, 630),
            "drag.png": (width, 630), "short.png": (width, 630),
            "multipkg.png": (width, 630),
            "dependency-disclaimer.png": (width, 630),
            "service-locked.png": (width, 630),
            "actions-only.png": (width, 630),
            "dlt-context.png": (width, 630),
            "picker-scroll.png": (width, 630)}
for name, size in expected.items():
    path = out / name
    assert path.is_file(), f"missing {path}"
    image = Image.open(path).convert("RGB")
    assert image.size == size, (name, image.size, size)
    nonblank = sum(1 for pixel in image.getdata() if max(pixel) > 8)
    assert nonblank > 500, (name, nonblank)
    print(f"PASS: {name} {image.size} nonblank={nonblank}")
PY
done

echo "PASS: Tweaks settings page (offscreen Qt 6, 1280 and 1920)"
