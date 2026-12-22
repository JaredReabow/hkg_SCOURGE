#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline patcher/icon gate for the SCOURGE overlay and the production adapter.
# Uses the repo's existing fixture QML; it does not claim a Qt runtime pass
# (that is the Qt/VM gate).
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
ADAPTER="$HERE/artifacts/qml/AppHomeScreen/qml_eco3.0/component/scourge-adapter"
STOCK="$ROOT/packages/battery/backup/hello/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
REAL_STOCK="$ROOT/packages/wifi/base/stock/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
[ -f "$STOCK" ] && [ -f "$REAL_STOCK" ] || { echo "fixture QML missing" >&2; exit 1; }
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-ui.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
python3 "$HERE/scripts/make_icons.py" >/dev/null

python3 "$HERE/scripts/patch_advanced.py" "$STOCK" "$TMP/advanced.qml" >/dev/null
python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced.qml" "$TMP/advanced-adapter.qml" >/dev/null
python3 "$HERE/scripts/check_adapter_patch.py" "$TMP/advanced-adapter.qml" "$ADAPTER"

# Syntax gate for the generated host: vendor imports/types are unavailable on
# this host, so disable import analysis and keep only the parser verdict.
QML_LINT=$(command -v qmllint || true)
[ -n "$QML_LINT" ] || QML_LINT=/usr/lib/qt6/bin/qmllint
if [ -x "$QML_LINT" ]; then
    if ! "$QML_LINT" --bare --import disable "$TMP/advanced-adapter.qml" \
            >"$TMP/lint.txt" 2>&1; then
        cat "$TMP/lint.txt" >&2
        echo "FAIL: qmllint rejected the patched Advanced QML" >&2
        exit 1
    fi
fi

python3 - "$TMP/advanced-adapter.qml" "$HERE/artifacts/assets/scourge" "$ROOT/packages/common" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[3])
import check_layout
text = Path(sys.argv[1]).read_text()
check_layout.check(text, required=("scourge",))
assert text.count("ScourgeTile") == 3, text.count("ScourgeTile")
assert text.count("ScourgePage") == 1, text.count("ScourgePage")
assert "id: scourgePage" in text
assert "firstEmptySlot(" in text
assert text.count("AdapterLane {") == 3
assert text.count("AdapterPageHost {") == 1
assert text.count('import "../component/scourge-adapter"') == 1
assert text.count("// SCOURGE_ADAPTER_V1") == 6, text.count("// SCOURGE_ADAPTER_V1")
assert "adapterReserves(p + 1" in text
assert "onOpened: scourgePage.close()" in text
assert "target: scourgePage" in text
assert "property bool scourgeTerminalOsk: false" in text
assert "isEnable: !AppHomeModel.sysPopupShowing || scourgeTerminalOsk" in text
assert "onTerminalOskActiveChanged: root.scourgeTerminalOsk = terminalOskActive" in text
from PIL import Image
icon_dir = Path(sys.argv[2])
for name in ("scourge_icon_n.png", "scourge_icon_p.png", "scourge_icon_d.png"):
    im = Image.open(icon_dir / name).convert("RGBA")
    assert im.size == (99, 99), (name, im.size)
    colors = {px for px in im.getdata() if px[3] > 0}
    assert len(colors) >= 2, (name, colors)
print("PASS: SCOURGE tile/page + production adapter patchers and two-color icons")
PY

# main.qml dimBG exemption patcher: synthetic minimal fixture (no OEM files).
cat > "$TMP/main-fixture.qml" <<'EOF'
import QtQuick 2.2

Rectangle {
    id: root
    property var current_loader: loader_2
    Loader {
        id: loader_1
    }
    Loader {
        id: loader_2
    }

    Rectangle {
        id: dimBG
        visible: AppHomeModel.sysPopupShowing
        z: 4
        MouseArea { anchors.fill: parent }
    }
}
EOF
python3 "$HERE/scripts/patch_main.py" "$TMP/main-fixture.qml" "$TMP/main-out.qml" >/dev/null
python3 "$HERE/scripts/patch_main.py" "$TMP/main-out.qml" "$TMP/main-out-2.qml" >/dev/null
cmp "$TMP/main-out.qml" "$TMP/main-out-2.qml" || {
    echo "FAIL: main.qml patcher is not idempotent" >&2
    exit 1
}
python3 - "$TMP/main-fixture.qml" "$TMP/main-out.qml" <<'PY'
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text()
out = Path(sys.argv[2]).read_text()
assert "scourgeTerminalOsk" not in src
assert "loader_1.item.scourgeTerminalOsk" in out
assert "loader_2.item.scourgeTerminalOsk" in out
assert "visible: AppHomeModel.sysPopupShowing && !(" in out
assert out.count("Rectangle {") == src.count("Rectangle {")
print("PASS: main.qml dimBG OSK exemption checks both loaders and is idempotent")
PY
sed '/id: loader_2/d' "$TMP/main-fixture.qml" > "$TMP/main-noloader2.qml"
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-noloader2.qml" \
        "$TMP/main-noloader2-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a host without loader_2" >&2
    exit 1
fi
python3 - "$TMP/main-fixture.qml" "$TMP/main-commented-loader2.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
needle = "    Loader {\n        id: loader_2\n    }\n"
assert needle in text
Path(sys.argv[2]).write_text(text.replace(
    needle,
    "    /*\n    Loader {\n        id: loader_2\n    }\n    */\n", 1))
PY
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-commented-loader2.qml" \
        "$TMP/main-commented-loader2-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a commented-out loader_2" >&2
    exit 1
fi
python3 - "$TMP/main-fixture.qml" "$TMP/main-dup-loader1.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
needle = "    Loader {\n        id: loader_2\n    }\n"
assert needle in text
Path(sys.argv[2]).write_text(text.replace(
    needle, needle + "    Loader {\n        id: loader_1\n    }\n", 1))
PY
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-dup-loader1.qml" \
        "$TMP/main-dup-loader1-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a duplicate loader_1" >&2
    exit 1
fi
sed 's/visible: AppHomeModel.sysPopupShowing/visible: true/' \
    "$TMP/main-fixture.qml" > "$TMP/main-bad.qml"
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-bad.qml" \
        "$TMP/main-bad-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a variant without dimBG visibility" >&2
    exit 1
fi
sed 's/visible: AppHomeModel.sysPopupShowing/visible: AppHomeModel.sysPopupShowing \&\& false/' \
    "$TMP/main-fixture.qml" > "$TMP/main-wrong.qml"
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-wrong.qml" \
        "$TMP/main-wrong-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a wrong dimBG expression" >&2
    exit 1
fi
sed 's/visible: AppHomeModel.sysPopupShowing/\/\/ scourgeTerminalOsk/' \
    "$TMP/main-fixture.qml" > "$TMP/main-comment.qml"
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-comment.qml" \
        "$TMP/main-comment-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a comment-only OSK token" >&2
    exit 1
fi
python3 - "$TMP/main-fixture.qml" "$TMP/main-commentblock.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
needle = "        visible: AppHomeModel.sysPopupShowing\n"
assert needle in text
Path(sys.argv[2]).write_text(text.replace(
    needle,
    "        /*\n        visible: AppHomeModel.sysPopupShowing\n        */\n",
    1))
PY
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-commentblock.qml" \
        "$TMP/main-commentblock-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a commented-out dimBG binding" >&2
    exit 1
fi
python3 - "$TMP/main-fixture.qml" "$TMP/main-nested.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
visible = "        visible: AppHomeModel.sysPopupShowing\n"
area = "        MouseArea { anchors.fill: parent }\n"
assert visible in text and area in text
text = text.replace(visible, "", 1).replace(area,
    "        MouseArea {\n"
    "            visible: AppHomeModel.sysPopupShowing\n"
    "            anchors.fill: parent\n"
    "        }\n", 1)
Path(sys.argv[2]).write_text(text)
PY
if python3 "$HERE/scripts/patch_main.py" "$TMP/main-nested.qml" \
        "$TMP/main-nested-out.qml" >/dev/null 2>&1; then
    echo "FAIL: main.qml patcher accepted a nested dimBG visible binding" >&2
    exit 1
fi
python3 - "$STOCK" "$TMP/commented-enable.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
needle = "    isEnable: !AppHomeModel.sysPopupShowing\n"
assert needle in text
Path(sys.argv[2]).write_text(text.replace(
    needle, "    /*\n    isEnable: !AppHomeModel.sysPopupShowing\n    */\n", 1))
PY
if python3 "$HERE/scripts/patch_advanced.py" "$TMP/commented-enable.qml" \
        "$TMP/commented-enable-out.qml" >/dev/null 2>&1; then
    echo "FAIL: advanced patcher accepted a commented-out root isEnable" >&2
    exit 1
fi
sed 's/isEnable: !AppHomeModel.sysPopupShowing/isEnable: true/' "$STOCK" \
    > "$TMP/no-enable.qml"
if python3 "$HERE/scripts/patch_advanced.py" "$TMP/no-enable.qml" \
        "$TMP/no-enable-out.qml" >/dev/null 2>&1; then
    echo "FAIL: advanced patcher accepted a root without isEnable" >&2
    exit 1
fi
python3 - "$STOCK" "$TMP/child-enable.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text()
needle = "    isEnable: !AppHomeModel.sysPopupShowing\n"
assert needle in text
replacement = ("    // root isEnable removed\n"
               "    Item {\n"
               "        isEnable: !AppHomeModel.sysPopupShowing\n"
               "    }\n")
Path(sys.argv[2]).write_text(text.replace(needle, replacement, 1))
PY
if python3 "$HERE/scripts/patch_advanced.py" "$TMP/child-enable.qml" \
        "$TMP/child-enable-out.qml" >/dev/null 2>&1; then
    echo "FAIL: advanced patcher rewrote a child isEnable, not the root" >&2
    exit 1
fi
sed 's/^QRootScreen {/QRootScreen {\n}\n\nQRootScreen {/' "$STOCK" \
    > "$TMP/two-roots.qml"
if python3 "$HERE/scripts/patch_advanced.py" "$TMP/two-roots.qml" \
        "$TMP/two-roots-out.qml" >/dev/null 2>&1; then
    echo "FAIL: advanced patcher accepted duplicate QRootScreen roots" >&2
    exit 1
fi

python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced-adapter.qml" "$TMP/advanced-adapter-2.qml" >/dev/null
cmp "$TMP/advanced-adapter.qml" "$TMP/advanced-adapter-2.qml" || {
    echo "FAIL: adapter patcher is not idempotent" >&2
    exit 1
}

# A source pin stays meaningful across a re-run: the patch records the
# unpatched file's hash, so the same pin verifies the no-op.
STOCK_SHA=$(sha256sum "$TMP/advanced.qml" | cut -d' ' -f1)
python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced.qml" "$TMP/pinned-ok.qml" \
    --expected-sha256 "$STOCK_SHA" >/dev/null
cmp "$TMP/advanced-adapter.qml" "$TMP/pinned-ok.qml" || {
    echo "FAIL: a correct build pin changed the adapter output" >&2
    exit 1
}
python3 "$HERE/scripts/patch_adapter.py" "$TMP/pinned-ok.qml" \
    "$TMP/pinned-ok-2.qml" --expected-sha256 "$STOCK_SHA" >/dev/null
cmp "$TMP/pinned-ok.qml" "$TMP/pinned-ok-2.qml" || {
    echo "FAIL: adapter patcher changed an already patched pinned file" >&2
    exit 1
}

# CRLF input must stay CRLF; inserted lines are not normalized to LF.
python3 - "$TMP/advanced.qml" "$TMP/advanced-crlf.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
Path(sys.argv[2]).write_bytes(text.replace("\n", "\r\n").encode("utf-8"))
PY
python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced-crlf.qml" \
    "$TMP/advanced-crlf-out.qml" >/dev/null
python3 - "$TMP/advanced-crlf-out.qml" <<'PY'
import sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
assert b"\r\n" in data, "patched CRLF file lost its CRLF endings"
assert b"\n" not in data.replace(b"\r\n", b""), "patched CRLF file gained a lone LF"
PY
python3 "$HERE/scripts/check_adapter_patch.py" "$TMP/advanced-crlf-out.qml" \
    "$ADAPTER" >/dev/null
CRLF_SHA=$(sha256sum "$TMP/advanced-crlf.qml" | cut -d' ' -f1)
python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced-crlf-out.qml" \
    "$TMP/advanced-crlf-out-2.qml" --expected-sha256 "$CRLF_SHA" >/dev/null
cmp "$TMP/advanced-crlf-out.qml" "$TMP/advanced-crlf-out-2.qml" || {
    echo "FAIL: CRLF adapter no-op changed bytes" >&2
    exit 1
}

# A file with mixed endings is refused, never silently normalized.
python3 - "$TMP/advanced.qml" "$TMP/advanced-mixed.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
lines = text.split("\n")
Path(sys.argv[2]).write_bytes(
    "\n".join(lines[:2]).encode("utf-8") + b"\r\n" +
    "\n".join(lines[2:]).encode("utf-8"))
PY
if python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced-mixed.qml" \
        "$TMP/advanced-mixed-out.qml" >/dev/null 2>&1; then
    echo "FAIL: adapter patcher accepted mixed line endings" >&2
    exit 1
fi

# Unknown stock variants must stop, not be best-effort patched.
sed 's/id: menuPage2/id: menuPage9/' "$TMP/advanced.qml" > "$TMP/unknown.qml"
if python3 "$HERE/scripts/patch_adapter.py" "$TMP/unknown.qml" "$TMP/unknown-out.qml" >/dev/null 2>&1; then
    echo "FAIL: adapter patcher accepted unknown stock QML" >&2
    exit 1
fi
# The adapter also refuses a file that never got patch_advanced.
if python3 "$HERE/scripts/patch_adapter.py" "$STOCK" "$TMP/no-payload.qml" >/dev/null 2>&1; then
    echo "FAIL: adapter patcher accepted QML without the SCOURGE payload" >&2
    exit 1
fi
# An explicit build pin must reject the wrong input...
if python3 "$HERE/scripts/patch_adapter.py" "$TMP/advanced.qml" "$TMP/pinned.qml" \
        --expected-sha256 0000000000000000000000000000000000000000000000000000000000000000 \
        >/dev/null 2>&1; then
    echo "FAIL: adapter patcher ignored the expected sha256 pin" >&2
    exit 1
fi
# ...and the wrong pin must not be accepted on an already patched file either.
if python3 "$HERE/scripts/patch_adapter.py" "$TMP/pinned-ok.qml" \
        "$TMP/pinned-bad.qml" \
        --expected-sha256 0000000000000000000000000000000000000000000000000000000000000000 \
        >/dev/null 2>&1; then
    echo "FAIL: adapter patcher ignored the pin on an already patched file" >&2
    exit 1
fi

echo "PASS: adapter patcher idempotent, preserves CRLF, keeps the source pin verifiable, rejects unknown stock, a wrong build pin and mixed line endings"

# Alpha AltUI patcher: works on both the stock VM host and the adapter-patched
# car host, is idempotent, and leaves the legacy/adapter checks intact.
python3 "$HERE/scripts/patch_altui.py" "$REAL_STOCK" "$TMP/stock-altui.qml" >/dev/null
python3 "$HERE/scripts/patch_altui.py" "$TMP/stock-altui.qml" "$TMP/stock-altui-2.qml" >/dev/null
cmp "$TMP/stock-altui.qml" "$TMP/stock-altui-2.qml" || {
    echo "FAIL: AltUI patcher is not idempotent on authentic stock QML" >&2
    exit 1
}
python3 "$HERE/scripts/patch_altui.py" "$TMP/advanced-adapter.qml" "$TMP/advanced-altui.qml" >/dev/null
python3 "$HERE/scripts/patch_altui.py" "$TMP/advanced-altui.qml" "$TMP/advanced-altui-2.qml" >/dev/null
cmp "$TMP/advanced-altui.qml" "$TMP/advanced-altui-2.qml" || {
    echo "FAIL: AltUI patcher is not idempotent on adapter host" >&2
    exit 1
}
python3 - "$TMP/stock-altui.qml" "$TMP/advanced-altui.qml" <<'PY'
import sys
from pathlib import Path
stock = Path(sys.argv[1]).read_text()
adapter = Path(sys.argv[2]).read_text()
for name, text in (("stock", stock), ("adapter", adapter)):
    assert text.count('import "../component/scourge-altui"') == 1, name
    assert text.count("property bool altUiOpen: false") == 1, name
    assert text.count("AltUIPage {") == 1, name
    assert text.count("visible: !root.altUiOpen") == 1, name
    assert "onAltUiOpenChanged:" in text, name
    assert "indicatorGroup.visible = true" in text, name
    assert "onCloseRequested: root.altUiOpen = false" in text, name
assert stock.count("AltUITile {") == 1, stock.count("AltUITile {")
assert stock.count("// SCOURGE_ALTUI_V1") == 2, stock.count("// SCOURGE_ALTUI_V1")
assert "x: menuPage2.x + (k_nbrOfColumns - 1) * k_itemWidth" in stock
import re
assert adapter.count("AltUITile {") == 3, adapter.count("AltUITile {")
assert adapter.count("// SCOURGE_ALTUI_V1") == 4, adapter.count("// SCOURGE_ALTUI_V1")
# hello fixture: HelloTile ordinal 0, ScourgeTile ordinal 1 -> AltUI ordinal 2.
for page in (1, 2, 3):
    assert re.search(r"AltUITile \{\s*id: altUiTile" + str(page)
                     + r"\s*\n\s*property var slot: root\.firstEmptySlot\(2\)",
                     adapter), page
assert "id: altUiTile" in adapter and adapter.count("id: altUiTile") == 3
assert "// SCOURGE_ADAPTER_V1" in adapter
assert adapter.count("adapterHostEnabled: true") == 1
assert "scourgeSlot: firstEmptySlot(1)" in adapter
assert "onScourgeRequested:" in adapter and "adapterPageHost.open(entry)" in adapter
assert "adapterHostEnabled: true" not in stock
assert "startHideIndicator()" in stock and "startHideIndicator()" in adapter
PY
if [ -x "$QML_LINT" ]; then
    if ! "$QML_LINT" --bare --import disable "$TMP/advanced-altui.qml" >"$TMP/lint-altui.txt" 2>&1; then
        cat "$TMP/lint-altui.txt" >&2
        echo "FAIL: qmllint rejected the AltUI-patched Advanced QML" >&2
        exit 1
    fi
fi
# CRLF stock host must remain CRLF and refused anchors must stop.
python3 - "$REAL_STOCK" "$TMP/stock-crlf.qml" <<'PY'
import sys
from pathlib import Path
text = Path(sys.argv[1]).read_text(encoding="utf-8")
Path(sys.argv[2]).write_bytes(text.replace("\n", "\r\n").encode("utf-8"))
PY
python3 "$HERE/scripts/patch_altui.py" "$TMP/stock-crlf.qml" "$TMP/stock-crlf-out.qml" >/dev/null
python3 - "$TMP/stock-crlf-out.qml" <<'PY'
import sys
from pathlib import Path
data = Path(sys.argv[1]).read_bytes()
assert b"\r\n" in data and b"\n" not in data.replace(b"\r\n", b"")
PY
sed 's/id: homepage/id: homepageMissing/' "$REAL_STOCK" > "$TMP/no-homepage.qml"
if python3 "$HERE/scripts/patch_altui.py" "$TMP/no-homepage.qml" "$TMP/no-homepage-out.qml" >/dev/null 2>&1; then
    echo "FAIL: AltUI patcher accepted QML without the homepage anchor" >&2
    exit 1
fi
echo "PASS: AltUI patcher works on stock and adapter hosts, idempotent, preserves CRLF, rejects unknown anchors"
