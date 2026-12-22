#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Insert the AirPlay tile and status overlay into the current Advanced home QML.
# This is an install-time text patcher, so it follows whatever Hello/Battery/
# WiFi/Tweaks base is already on the car instead of shipping a matrix of OEM
# derived variants. It uses only POSIX shell/awk/sed (the unit has no Python).
#
# Usage: patch_advanced.sh <input.qml> <output.qml>
set -eu
SRC=${1:?input qml}
DST=${2:?output qml}
MARK="AIRPLAY_PAYLOAD_260128"
TMP=$(mktemp -d "${TMPDIR:-/tmp}/airplay-qml.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

[ -f "$SRC" ] || { echo "missing $SRC" >&2; exit 1; }
if grep -q "$MARK" "$SRC" 2>/dev/null; then
    echo "already patched: $SRC" >&2
    exit 1
fi
if [ "$(grep -c '^    Component\.onCompleted: {' "$SRC" 2>/dev/null || true)" -ne 1 ]; then
    echo "overlay anchor not found once in $SRC" >&2
    exit 1
fi
for page_id in menuPage menuPage2 menuPage3; do
    if ! grep -q "id: $page_id$" "$SRC" 2>/dev/null && \
       ! grep -q "id: $page_id[^A-Za-z0-9_]" "$SRC" 2>/dev/null; then
        echo "page anchor $page_id missing in $SRC" >&2
        exit 1
    fi
done

count=0
for tile in helloTile1 wifiTile1 tweaksTile1 batteryTile1 airplayTile1; do
    if grep -q "id: $tile" "$SRC" 2>/dev/null; then
        count=$((count + 1))
    fi
done

cat > "$TMP/helper" <<'EOF'
    function emptySlots(pageModel) {
        var slots = []
        if (!pageModel) return slots
        var n = pageModel.getCount ? pageModel.getCount() : pageModel.count
        for (var i = 0; i < n; i++) {
            var item = pageModel.getItem ? pageModel.getItem(i) : null
            var isEmpty = true
            if (item) {
                if (typeof item.isEditingVisible === "function") {
                    isEmpty = !item.isEditingVisible()
                } else if (typeof item.visible !== "undefined") {
                    isEmpty = item.visible !== true
                } else {
                    isEmpty = false
                }
            }
            if (isEmpty) slots.push(i)
        }
        for (var j = n; j < nbrItemsPerPage; j++) slots.push(j)
        return slots
    }

    // menuPageN already sits below the top menu bar; callers add row offsets.
    function firstEmptySlot(customIndex) {
        var remaining = customIndex
        for (var p = 0; p < totalPagesNormalMode; p++) {
            var slots = emptySlots(getPageDisplayListModel(p))
            if (remaining < slots.length) {
                return { page: p, index: slots[remaining] }
            }
            remaining -= slots.length
        }
        return null
    }

EOF

cat > "$TMP/tiles" <<EOF
                AirPlayTile {
                    id: airplayTile1
                    property var slot: firstEmptySlot($count)
                    visible: slot !== null && slot.page === 0
                    x: menuPage.x + (visible ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: menuPage.y + (visible ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 5
                    onClicked: airplayOverlay.open()
                }
                AirPlayTile {
                    id: airplayTile2
                    property var slot: firstEmptySlot($count)
                    visible: slot !== null && slot.page === 1
                    x: menuPage2.x + (visible ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: menuPage2.y + (visible ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 5
                    onClicked: airplayOverlay.open()
                }
                AirPlayTile {
                    id: airplayTile3
                    property var slot: firstEmptySlot($count)
                    visible: slot !== null && slot.page === 2
                    x: menuPage3.x + (visible ? (slot.index % k_nbrOfColumns) * k_itemWidth : 0)
                    y: menuPage3.y + (visible ? Math.floor(slot.index / k_nbrOfColumns) * k_itemHeight : 0)
                    width: k_itemWidth
                    height: k_itemHeight
                    z: 5
                    onClicked: airplayOverlay.open()
                }
EOF

cat > "$TMP/overlay" <<'EOF'
    AirPlayPage {
        id: airplayOverlay
        x: 0
        y: ConstantModel.MENU_BAR_Y
        width: AppHomeModel.isWideScr ? DEVICE_WIDTH : ConstantModel.SCREEN_WIDTH
        height: DEVICE_HEIGHT - ConstantModel.MENU_BAR_Y
        z: 2000
        onGoHome: close()
    }

EOF

# Add the allocator only when another package has not already installed it.
if ! grep -q 'function firstEmptySlot(' "$SRC"; then
    if [ "$(grep -c '^    function getPageDisplayListModel(index)' "$SRC" 2>/dev/null || true)" -ne 1 ]; then
        echo "allocator anchor not found once in $SRC" >&2
        exit 1
    fi
    awk -v helper="$TMP/helper" '
        /^    function getPageDisplayListModel\(index\)/ && !done {
            while ((getline line < helper) > 0) print line
            close(helper)
            done=1
        }
        { print }
    ' "$SRC" > "$TMP/with-helper"
else
    cp "$SRC" "$TMP/with-helper"
fi

awk -v tiles="$TMP/tiles" -v overlay="$TMP/overlay" '
    /^    Component\.onCompleted: \{/ && !done {
        while ((getline line < overlay) > 0) print line
        close(overlay)
        while ((getline line < tiles) > 0) print line
        close(tiles)
        done=1
    }
    { print }
' "$TMP/with-helper" > "$TMP/patched"

{
    echo "// AIRPLAY_PAYLOAD_260128"
    cat "$TMP/patched"
} > "$DST"
echo "patched $SRC -> $DST (tile_index=$count)"
