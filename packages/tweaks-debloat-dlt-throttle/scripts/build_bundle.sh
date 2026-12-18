#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
# Assemble the schema-2 bundle for scourge-pkg under out/bundle/tweaks-debloat-dlt-throttle.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT="$ROOT/out/bundle/tweaks-debloat-dlt-throttle"
python3 "$HERE/build_manifest.py"
case "$OUT" in
    "$ROOT"/out/bundle/*) ;;
    *) echo "refusing unsafe bundle path: $OUT" >&2; exit 1 ;;
esac
rm -rf "$OUT"
mkdir -p "$OUT"
cp "$ROOT/manifest.json" "$OUT/manifest.json"
cp -a "$ROOT/out/usb/payload" "$OUT/payload"
python3 - "$OUT" <<'PYBUNDLE'
import hashlib, json, sys
from pathlib import Path
bundle = Path(sys.argv[1])
manifest = json.loads((bundle / "manifest.json").read_text())
for entry in manifest["files"]:
    staged = bundle / "payload" / entry["payload"]
    if not staged.is_file():
        raise SystemExit(f"bundle missing payload {entry['payload']}")
    data = staged.read_bytes()
    if hashlib.sha256(data).hexdigest() != entry["sha256"] or len(data) != entry["size"]:
        raise SystemExit(f"bundle payload pin mismatch: {entry['payload']}")
print(f"bundle ok: {bundle}")
PYBUNDLE
echo "bundle: $OUT"
