#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Build the schema-2 netbridge bundle (manifest.json + payload/).
#
# Committed manifest.json is the fresh-install variant (prior: absent).
# For a deployed install, pass --upgrade-0.1.0, --upgrade-0.1.1,
# --upgrade-0.1.2 or --upgrade-0.1.3 to add the known prior hashes to the
# generated bundle manifest only.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
OUT="$ROOT/out/bundle/netbridge"
UPGRADE=""

for arg in "$@"; do
    case "$arg" in
        --upgrade-0.1.0) UPGRADE=0.1.0 ;;
        --upgrade-0.1.1) UPGRADE=0.1.1 ;;
        --upgrade-0.1.2) UPGRADE=0.1.2 ;;
        --upgrade-0.1.3) UPGRADE=0.1.3 ;;
        -h|--help)
            echo "usage: $0 [--upgrade-0.1.0|--upgrade-0.1.1|--upgrade-0.1.2|--upgrade-0.1.3]"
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
if [ -n "$UPGRADE" ]; then
    python3 - "$OUT/manifest.json" "$UPGRADE" <<'PY'
import json, sys
from pathlib import Path
path = Path(sys.argv[1])
from_version = sys.argv[2]
manifest = json.loads(path.read_text())
page_priors = {
    "0.1.0": "217c89dd9626d2cb7cdb384c358f51d29c8057293c5abdf55f5188c2e7e3f3e8",
    "0.1.1": "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
    "0.1.2": "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
    "0.1.3": "c09b115ecb5b72495b38842d044f7cacd914c76b060bc4956d7f4d0d7423201c",
}
daemon_priors = {
    "0.1.0": "8493bb6697c6b60cf57aac38fe8bc1607d7526e8d2cbc7f4bbe12a3acac904e1",
    "0.1.1": "8493bb6697c6b60cf57aac38fe8bc1607d7526e8d2cbc7f4bbe12a3acac904e1",
    "0.1.2": "804c22e008d94c859e849406844d4ac104fa2a7ab0bf199414273a81e11bf965",
    "0.1.3": "ebf859b13321dfecbc0e3f903f2ab0e1a5e3ca5d385af505fd8716513ed25c42",
}
priors = {
    "bin/netbridge_daemon": daemon_priors[from_version],
    "systemd/netbridge-daemon.service": "5e2565a760fb8be146ffa45e4c516238a7df7183acb90f86862a9d010d986ef4",
    "qml/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/netbridge/Page.qml":
        page_priors[from_version],
}
for spec in manifest["files"]:
    prior = priors.get(spec["payload"])
    if prior is None:
        raise SystemExit(f"no {from_version} prior for {spec['payload']}")
    spec["prior"] = {"kind": "sha256", "value": prior}
path.write_text(json.dumps(manifest, indent=2) + "\n")
print(f"patched bundle manifest with {from_version} priors")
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
