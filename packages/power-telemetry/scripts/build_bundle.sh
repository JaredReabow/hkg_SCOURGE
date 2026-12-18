#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the schema-2 power-telemetry bundle (manifest.json + payload/).
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT="$ROOT/out/bundle/power-telemetry"
python3 "$ROOT/scripts/build_manifest.py" --write
rm -rf "$OUT"
mkdir -p "$OUT"
cp "$ROOT/manifest.json" "$OUT/manifest.json"
cp -R "$ROOT/out/usb/payload" "$OUT/payload"
python3 - "$OUT/manifest.json" "$OUT" <<'PY'
import hashlib, json, sys
from pathlib import Path
manifest = json.loads(Path(sys.argv[1]).read_text())
root = Path(sys.argv[2])
for entry in manifest["payload"]:
    data = (root / "payload" / entry["path"]).read_bytes()
    if hashlib.sha256(data).hexdigest() != entry["sha256"] or len(data) != entry["size"]:
        raise SystemExit(f"payload mismatch: {entry['path']}")
print(f"bundle ready: {root}")
PY
