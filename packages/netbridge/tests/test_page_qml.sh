#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 offscreen test for the actual Pi Netbridge provider page.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
REPO=$(CDPATH= cd -- "$ROOT/../.." && pwd)
PAGE="$REPO/packages/scourge-ui/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml"
SUPPORT="$REPO/packages/scourge-ui/tests/networking/support"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/netbridge-qml.XXXXXX")
OUT="${SCOURGE_QT_OUT:-/tmp/opencode/netbridge-qt}"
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
[ -x "$RUNNER" ] || { echo "qmltestrunner (Qt 6) is required" >&2; exit 1; }
[ -f "$PAGE" ] || { echo "missing $PAGE" >&2; exit 1; }

mkdir -p "$WORK/common" "$WORK/stubs" "$OUT"
cp "$SUPPORT/common/QText.qml" "$WORK/common/"
cp "$SUPPORT/stubs/AppHomeModel.qml" "$SUPPORT/stubs/qmldir" "$WORK/stubs/"
sed -e 's|import QtQuick 2.2|import QtQuick 6.0|' \
    -e 's|import "\.\./\.\./\.\./component/common"|import "common"|' \
    -e 's|^import QtQuick 6.0$|import QtQuick 6.0\nimport "stubs"|' \
    "$PAGE" > "$WORK/NetbridgePage.qml"

python3 "$HERE/page_stub.py" --ports-file "$WORK/ports.json" \
    --status-file "$WORK/status.json" >"$WORK/server.log" 2>&1 &
SERVER_PID=$!

waited=0
while [ ! -s "$WORK/ports.json" ]; do
    waited=$((waited + 1))
    if [ "$waited" -ge 100 ]; then
        cat "$WORK/server.log" >&2
        echo "netbridge stub did not start" >&2
        exit 1
    fi
    sleep 0.1
done
PORT=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["http"])' "$WORK/ports.json")
sed -e "s|@PORTS_URL@|file://$WORK/ports.json|g" \
    -e "s|@STATUS_URL@|file://$WORK/status.json|g" \
    -e "s|@OUT_DIR@|$OUT|g" \
    -e "s|@PORT@|$PORT|g" \
    "$HERE/tst_netbridge.qml" > "$WORK/tst_netbridge.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
export QML_XHR_ALLOW_FILE_READ=1

if ! ( cd "$WORK" && "$RUNNER" -input "$WORK/tst_netbridge.qml" \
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
for name in ("netbridge-pi-route.png", "netbridge-disabled.png"):
    path = out / name
    assert path.is_file(), f"missing {path}"
    image = Image.open(path).convert("RGB")
    nonblack = sum(1 for r, g, b in image.getdata() if max(r, g, b) > 8)
    assert nonblack > 500, (name, nonblack)
    print(f"PASS: {name} {image.size} nonblack={nonblack}")
PY

echo "PASS: Pi Netbridge provider page (offscreen)"
