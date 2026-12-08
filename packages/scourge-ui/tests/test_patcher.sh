#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline patcher/icon gate. Uses the repo's existing fixture QML; it does not
# claim a Qt runtime pass (that is the VM/Qt gate).
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
STOCK="$ROOT/packages/battery/backup/hello/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
[ -f "$STOCK" ] || { echo "fixture QML missing" >&2; exit 1; }
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-ui.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
python3 "$HERE/scripts/make_icons.py" >/dev/null
python3 "$HERE/scripts/patch_advanced.py" "$STOCK" "$TMP/advanced.qml" >/dev/null
python3 - "$TMP/advanced.qml" "$HERE/artifacts/assets/scourge" "$ROOT/packages/common" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, sys.argv[3])
import check_layout
text = Path(sys.argv[1]).read_text()
check_layout.check(text, required=("scourge",))
assert text.count("ScourgeTile") == 3, text.count("ScourgeTile")
assert "id: scourgePage" in text
assert "firstEmptySlot(" in text
from PIL import Image
icon_dir = Path(sys.argv[2])
for name in ("scourge_icon_n.png", "scourge_icon_p.png", "scourge_icon_d.png"):
    im = Image.open(icon_dir / name).convert("RGBA")
    assert im.size == (99, 99), (name, im.size)
    colors = {px for px in im.getdata() if px[3] > 0}
    assert len(colors) >= 2, (name, colors)
print("PASS: SCOURGE tile/page patcher and two-color icons")
PY
