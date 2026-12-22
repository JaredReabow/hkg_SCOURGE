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
[ -f "$STOCK" ] || { echo "fixture QML missing" >&2; exit 1; }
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
from PIL import Image
icon_dir = Path(sys.argv[2])
for name in ("scourge_icon_n.png", "scourge_icon_p.png", "scourge_icon_d.png"):
    im = Image.open(icon_dir / name).convert("RGBA")
    assert im.size == (99, 99), (name, im.size)
    colors = {px for px in im.getdata() if px[3] > 0}
    assert len(colors) >= 2, (name, colors)
print("PASS: SCOURGE tile/page + production adapter patchers and two-color icons")
PY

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
