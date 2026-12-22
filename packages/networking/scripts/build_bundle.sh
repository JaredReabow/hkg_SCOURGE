#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage the schema-2 Networking package bundle from the canonical UI artwork.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
ART="$ROOT/packages/scourge-ui/artifacts"
OUT=${1:-"$HERE/out/bundle"}

rm -rf "$OUT"
mkdir -p "$OUT/payload"
cp "$ART/qml/AppHomeScreen/qml_eco3.0/component/scourge-packages/networking/Tile.qml" \
   "$OUT/payload/Tile.qml"
cp "$ART/qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/networking/Page.qml" \
   "$OUT/payload/Page.qml"
cp "$ART/assets/networking/networking_icon_n.png" "$OUT/payload/networking_icon_n.png"
cp "$HERE/manifest.json" "$OUT/manifest.json"
chmod 0644 "$OUT/payload/"* "$OUT/manifest.json"

python3 - "$OUT/manifest.json" "$OUT" <<'PY'
import hashlib, json, sys
from pathlib import Path
manifest = json.loads(Path(sys.argv[1]).read_text())
root = Path(sys.argv[2])
for entry in manifest["payload"]:
    path = root / "payload" / entry["path"]
    data = path.read_bytes()
    got = hashlib.sha256(data).hexdigest()
    if got != entry["sha256"] or len(data) != entry["size"]:
        raise SystemExit(f"manifest payload mismatch for {entry['path']}: "
                         f"{got}/{len(data)} != {entry['sha256']}/{entry['size']}")
print(f"bundle ready: {root} ({len(manifest['payload'])} payload files)")
PY
