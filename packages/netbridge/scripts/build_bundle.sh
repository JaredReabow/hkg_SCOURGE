#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the schema-2 netbridge bundle (manifest.json + payload/).
#
# Committed manifest.json is the fresh-install variant (prior: absent).
# For the car's deployed 0.1.0 install, pass --upgrade-0.1.0 to add the
# known 0.1.0 prior hashes to the generated bundle manifest only.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT="$ROOT/out/bundle/netbridge"
UPGRADE=0

for arg in "$@"; do
    case "$arg" in
        --upgrade-0.1.0) UPGRADE=1 ;;
        -h|--help)
            echo "usage: $0 [--upgrade-0.1.0]"
            exit 0
            ;;
        *)
            echo "unknown option: $arg" >&2
            exit 2
            ;;
    esac
done

python3 "$ROOT/scripts/build_manifest.py"
rm -rf "$OUT"
mkdir -p "$OUT"
cp "$ROOT/manifest.json" "$OUT/manifest.json"
cp -R "$ROOT/out/usb/payload" "$OUT/payload"
if [ "$UPGRADE" -eq 1 ]; then
    python3 - "$OUT/manifest.json" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
manifest = json.loads(path.read_text())
priors = {
    "bin/netbridge_daemon": "8493bb6697c6b60cf57aac38fe8bc1607d7526e8d2cbc7f4bbe12a3acac904e1",
    "systemd/netbridge-daemon.service": "5e2565a760fb8be146ffa45e4c516238a7df7183acb90f86862a9d010d986ef4",
    "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml":
        "217c89dd9626d2cb7cdb384c358f51d29c8057293c5abdf55f5188c2e7e3f3e8",
}
for spec in manifest["files"]:
    prior = priors.get(spec["payload"])
    if prior is None:
        raise SystemExit(f"no 0.1.0 prior for {spec['payload']}")
    spec["prior"] = {"kind": "sha256", "value": prior}
path.write_text(json.dumps(manifest, indent=2) + "\n")
print("patched bundle manifest with 0.1.0 priors")
PY
fi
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
        raise SystemExit(f"payload mismatch for {entry['path']}")
print(f"bundle ready: {root} ({len(manifest['payload'])} payload files)")
PY
