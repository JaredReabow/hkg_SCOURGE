#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline Qt 6 stub gate for AltUIGrid filtering/order/reserved/edit cells.
# Package/legacy overlay and full AltUIPage lifecycle are VM/manual evidence,
# not exercised by this stub gate.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
PKG=$(CDPATH= cd -- "$HERE/../.." && pwd)
SRC="$PKG/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-altui"
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-altui-grid.XXXXXX")
trap 'rm -rf "$WORK"' EXIT HUP INT TERM

RUNNER="${QMLTESTRUNNER:-$(command -v qmltestrunner 2>/dev/null || true)}"
[ -n "$RUNNER" ] || RUNNER=/usr/lib/qt6/bin/qmltestrunner
[ -x "$RUNNER" ] || {
    echo "qmltestrunner (Qt 6) is required; set QMLTESTRUNNER" >&2
    exit 1
}

mkdir -p "$WORK/component/scourge-altui" "$WORK/component/common" \
         "$WORK/Stubs" "$WORK/items"
cp "$SRC/AltUILayout.js" "$WORK/component/scourge-altui/AltUILayout.js"
sed -e 's|import QtQuick 2.0|import QtQuick 6.0|' \
    -e '/^import HMIEVENTS 1.0/d' \
    -e '/^import AppHome_Enum 1.0/d' \
    -e 's|^import "AltUILayout.js" as AltUILayout$|import "AltUILayout.js" as AltUILayout\nimport Stubs 1.0|' \
    "$SRC/AltUIGrid.qml" > "$WORK/component/scourge-altui/AltUIGrid.qml"
cat > "$WORK/component/QMenuItemNoDrag.qml" <<'EOF'
import QtQuick 6.0
Item {
    property bool firstPress: true
    property bool isEmptyItem: false
    property int fontSize: 39
}
EOF
cat > "$WORK/component/common/QEnlargedMouseArea.qml" <<'EOF'
import QtQuick 6.0
MouseArea {
    anchors.fill: parent
    property real widthLeftMultiple: 1.0
    property real widthRightMultiple: 1.0
    property real heightTopMultiple: 1.0
    property real heightBottomMultiple: 1.0
}
EOF
cat > "$WORK/component/common/QText.qml" <<'EOF'
import QtQuick 6.0
Text { color: "#e6edf5" }
EOF
cat > "$WORK/Stubs/qmldir" <<'EOF'
module Stubs
singleton AppHomeModel 1.0 AppHomeModel.qml
singleton defineModel 1.0 defineModel.qml
singleton HomeThemeHelper 1.0 HomeThemeHelper.qml
EOF
cat > "$WORK/Stubs/AppHomeModel.qml" <<'EOF'
pragma Singleton
import QtQuick 6.0
QtObject { property bool isWideScr: true }
EOF
cat > "$WORK/Stubs/defineModel.qml" <<'EOF'
pragma Singleton
import QtQuick 6.0
QtObject {
    property string prefixImg99: ""
    property string home_bg_icon_p: ""
    property string home_bg_icon_edit_p: ""
    property string home_bg_icon_edit_s_p: ""
}
EOF
cat > "$WORK/Stubs/HomeThemeHelper.qml" <<'EOF'
pragma Singleton
import QtQuick 6.0
QtObject {
    property string normalTextColor: "#e6edf5"
    property string pressTextColor: "#07a8df"
}
EOF
cp "$HERE/tst_altui_grid.qml" "$WORK/tst_altui_grid.qml"

export QT_QPA_PLATFORM=offscreen
export QT_QUICK_BACKEND=software
export QSG_RHI_BACKEND=software
export QML_IMPORT_PATH="$WORK"

if ! ( cd "$WORK" && "$RUNNER" -input "$WORK/tst_altui_grid.qml" \
        -o -,txt > "$WORK/runner.txt" 2>&1 ); then
    cat "$WORK/runner.txt" >&2
    echo "qmltestrunner failed" >&2
    exit 1
fi
cat "$WORK/runner.txt"
grep -q 'Totals:.*0 failed' "$WORK/runner.txt"
