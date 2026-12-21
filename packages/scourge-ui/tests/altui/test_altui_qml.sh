#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 gate for the experimental AltUI config schema reader/writer.
# Vendor Qt 5.4 and the authentic VM are exercised separately; this gate does
# not claim vendor or car validation.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/../.." && pwd)
SRC="$PKG/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-altui"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-altui-qt.XXXXXX")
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

cp "$SRC/AltUILayout.js" "$WORK/AltUILayout.js"
cp "$SRC/AltUITranslations.js" "$WORK/AltUITranslations.js"
sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
    "$SRC/AltUIConfig.qml" > "$WORK/AltUIConfig.qml"
cat > "$WORK/altui-fixture.json" <<'EOF'
{
  "schema": 1,
  "hidden": ["phone"],
  "order": [["ev", "map"], []]
}
EOF

python3 "$HERE/stub_config_writer.py" --port-file "$WORK/port" \
    --store "$WORK/posted.json" >"$WORK/stub.log" 2>&1 &
SERVER_PID=$!
waited=0
while [ ! -s "$WORK/port" ]; do
    waited=$((waited + 1))
    if [ "$waited" -ge 100 ]; then
        cat "$WORK/stub.log" >&2
        echo "config stub did not start" >&2
        exit 1
    fi
    sleep 0.1
done
PORT=$(tr -d '\n' < "$WORK/port")
sed -e "s|@BASE@|http://127.0.0.1:$PORT|g" \
    -e "s|@FILE_URL@|file://$WORK/altui-fixture.json|g" \
    "$HERE/tst_altui.qml" > "$WORK/tst_altui.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
export QML_XHR_ALLOW_FILE_READ=1

if ! ( cd "$WORK" && "$RUNNER" -input "$WORK/tst_altui.qml" \
        -o -,txt > "$WORK/runner.txt" 2>&1 ); then
    cat "$WORK/runner.txt" >&2
    echo "qmltestrunner failed" >&2
    exit 1
fi
cat "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"

python3 - "$WORK/posted.json" <<'PY'
import json
import pathlib
import sys

path = pathlib.Path(sys.argv[1])
assert path.is_file(), "successful save did not POST through the stub"
doc = json.loads(path.read_text())
assert doc["schema"] == 1, doc
assert doc["hidden"] == ["phone", "voice-memo"], doc
assert doc["order"] == [["ev", "map"], ["hyundai-live", "manual"]], doc
print("PASS: AltUI config parser, reload, save and failure paths (Qt 6 offline)")
PY
