#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 offscreen gate for the WIP Connect page shell. This is a proxy
# for vendor Qt 5.4 and does not claim render/touch/car validation.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
RUNNER="${QMLTESTRUNNER:-}"
if [ -z "$RUNNER" ]; then
    RUNNER=$(command -v qmltestrunner || true)
fi
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || {
    echo "qmltestrunner (Qt 6) is required" >&2
    exit 1
}
WORK=$(mktemp -d "${TMPDIR:-/tmp}/connect-ui-qml.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
QML="$ROOT/artifacts/qml/AppHomeScreen/qml_eco3.0"
cp "$QML/HomeScreen/scourge-packages/connect-ui/ConnectPage.qml" "$WORK/"
cp "$QML/HomeScreen/scourge-packages/connect-ui/Page.qml" "$WORK/"
cp "$QML/component/scourge-packages/connect-ui/Tile.qml" "$WORK/"
cp -R "$QML/component/scourge-packages/connect-ui/assets" "$WORK/assets"
cp "$HERE/tst_connect.qml" "$WORK/"
cd "$WORK"
QT_QPA_PLATFORM=offscreen \
QT_QUICK_BACKEND=software \
QSG_RHI_BACKEND=software \
"$RUNNER" -input "$WORK" -o -,txt
