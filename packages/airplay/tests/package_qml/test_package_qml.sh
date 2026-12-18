#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 offscreen layout gate for the packaged AirPlay page.
# Vendor Qt 5, the adapter host and the car remain separate gates.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
PAGE="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/airplay/Page.qml"
TILE="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/airplay/Tile.qml"
ADAPTER="$ROOT/../ui-adapter-spike/qml"
CONFIG="$ROOT/package/config/airplay.json"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/airplay-package-qml.XXXXXX")
OUT="${SCOURGE_QT_OUT:-/tmp/opencode/airplay-package-qt}"
STUB_PID=""
cleanup() {
    [ -z "$STUB_PID" ] || kill "$STUB_PID" 2>/dev/null || true
    rm -rf "$WORK"
}
trap cleanup EXIT HUP INT TERM

RUNNER="${QMLTESTRUNNER:-$(command -v qmltestrunner 2>/dev/null || true)}"
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || { echo "qmltestrunner (Qt 6) is required" >&2; exit 1; }
[ -f "$PAGE" ] || { echo "missing $PAGE" >&2; exit 1; }
[ -f "$TILE" ] || { echo "missing $TILE" >&2; exit 1; }
[ -f "$CONFIG" ] || { echo "missing $CONFIG" >&2; exit 1; }
for f in AdapterPageHost.qml AdapterTileDelegate.qml; do
    [ -f "$ADAPTER/$f" ] || { echo "missing $ADAPTER/$f" >&2; exit 1; }
done
[ -f "$HERE/stub_server.py" ] || { echo "missing $HERE/stub_server.py" >&2; exit 1; }
mkdir -p "$WORK/common" "$WORK/stubs" "$OUT"

# Loopback stub of the manager /service route and the receiver /status
# endpoint. The page tests point serviceUrl/statusUrl at it, so the gate
# exercises the real request bodies without a manager or a car.
PORT_FILE="$WORK/stub.port"
python3 "$HERE/stub_server.py" --port-file "$PORT_FILE" &
STUB_PID=$!
i=0
while [ ! -s "$PORT_FILE" ] && [ "$i" -lt 100 ]; do
    sleep 0.1
    i=$((i + 1))
done
[ -s "$PORT_FILE" ] || { echo "stub server did not start" >&2; exit 1; }
STUB_BASE="http://127.0.0.1:$(cat "$PORT_FILE")"

cp "$HERE/support/common/QText.qml" "$WORK/common/QText.qml"
cp "$ROOT/../scourge-ui/tests/networking/support/common/Q_ThemeImage.qml" \
    "$WORK/common/Q_ThemeImage.qml"
cp "$HERE/support/stubs/AppHomeModel.qml" "$WORK/stubs/AppHomeModel.qml"
cp "$HERE/support/stubs/qmldir" "$WORK/stubs/qmldir"
cp "$ADAPTER/AdapterPageHost.qml" "$ADAPTER/AdapterTileDelegate.qml" "$WORK/"
cp "$CONFIG" "$WORK/airplay.json.example"
printf '%s\n' '{"state":"on","video_active":false,"audio_active":false}' \
    > "$WORK/cached-status.json"
sed -e 's|import QtQuick 2.2|import QtQuick 6.0|' \
    -e '/^import HMIEVENTS/d' \
    -e 's|import "\.\./\.\./\.\./component/common"|import "common"|' \
    -e 's|import QtQuick 6.0|import QtQuick 6.0\nimport "stubs"|' \
    -e 's/HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY/0/g' \
    "$PAGE" > "$WORK/Page.qml"
sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
    -e '/^import HMIEVENTS/d' \
    -e '/^import AppHome_Enum/d' \
    -e 's|import "\.\./\.\./common"|import "common"|' \
    -e 's|import QtQuick 6.0|import QtQuick 6.0\nimport "stubs"|' \
    -e 's/ConstantModel.FONT_SIZE_39/39/g' \
    -e 's/HMIEVENTS.EVT_HOME_SOUND_BEEP_PLAY/0/g' \
    -e 's|defineModel.home_bg_icon_p|""|g' \
    -e 's|defineModel.home_bg_icon_n|""|g' \
    "$TILE" > "$WORK/Tile.qml"
mkdir -p "$WORK/assets"
cp "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/"\
"scourge-packages/airplay/assets/airplay_icon_n.png" "$WORK/assets/"
cp "$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0/component/"\
"scourge-packages/airplay/assets/airplay_icon_d.png" "$WORK/assets/"
sed -e "s|@OUT_DIR@|$OUT|g" "$HERE/tst_airplay.qml" > "$WORK/tst_airplay.qml"
sed -e "s|@CONFIG_URL@|file://$WORK/airplay.json.example|g" \
    "$HERE/tst_adapter_contract.qml" > "$WORK/tst_adapter_contract.qml"
sed -e "s|@CONFIG_URL@|file://$WORK/airplay.json.example|g" \
    -e "s|@CACHED_STATUS@|file://$WORK/cached-status.json|g" \
    -e "s|@STUB_SERVICE@|$STUB_BASE/service|g" \
    -e "s|@STUB_SERVICE403@|$STUB_BASE/service403|g" \
    -e "s|@STUB_STATUS@|$STUB_BASE/status|g" \
    -e "s|@STUB_REQUESTS@|$STUB_BASE/__requests|g" \
    "$HERE/tst_page_control.qml" > "$WORK/tst_page_control.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
export QML_XHR_ALLOW_FILE_READ=1

if ! ( cd "$WORK" && "$RUNNER" -input "$WORK" \
        -o -,txt > "$WORK/runner.txt" 2>&1 ); then
    cat "$WORK/runner.txt" >&2
    exit 1
fi
cat "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"

python3 - "$OUT" <<'PY'
import sys
from pathlib import Path
from PIL import Image

for width in (1280, 1920):
    path = Path(sys.argv[1]) / f"airplay-page-{width}.png"
    assert path.is_file(), f"missing {path}"
    image = Image.open(path).convert("RGB")
    assert image.size == (width, 630), (path, image.size)
    nonblack = sum(1 for r, g, b in image.getdata() if max(r, g, b) > 8)
    assert nonblack > 500, (path, nonblack)
    print(f"PASS: {path.name} {image.size} nonblack={nonblack}")
PY

echo "PASS: packaged AirPlay page layouts (Qt 6 offscreen)"
