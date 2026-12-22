#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# WS1a end-to-end: the manager publishes a registry generation from installed
# receipts, and the shared contract validator accepts it. Removing the receipt
# republishes with a tombstone, which the validator also accepts; the id is no
# longer live and the tombstone names the prior owner.
#
# Usage: sh packages/manager/tests/test_contrib_ownership.sh
# Builds the workspace binary with the pinned toolchain (scripts/test.sh env).
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TOOLCHAIN="${RUST_TOOLCHAIN_DIR:-$ROOT/third_party/rust/toolchain}"
CARGO="$TOOLCHAIN/bin/cargo"
[ -x "$CARGO" ] || { echo "ERROR: run scripts/00_fetch_rust.sh" >&2; exit 1; }
export PATH="$TOOLCHAIN/bin:$PATH"
export CARGO_HOME="${CARGO_HOME:-$ROOT/third_party/rust/cargo-home}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$ROOT/third_party/rust/build/manager-host}"
export CARGO_NET_OFFLINE=1
export SCOURGE_NO_SYSTEMD=1

WORK=$(mktemp -d)
trap 'rm -rf "$WORK"' EXIT INT TERM
export SCOURGE_ROOT="$WORK/rw_data/scourge"
export SCOURGE_FS_ROOT="$WORK"
mkdir -p "$SCOURGE_ROOT/state/installed" "$WORK/etc/systemd/system"
printf '{"gear":"P","known":true,"age_ms":0}\n' > "$SCOURGE_ROOT/vehicle.json"

revision() {
    cat "$SCOURGE_ROOT/state/registry.rev" 2>/dev/null | tr -d '\n' || printf '0'
}

# A receipt in the pre-WS1a shape: ownership is derived from the receipt id and
# manifest hash, so no owner record is stored anywhere.
cat > "$SCOURGE_ROOT/state/installed/demo.json" <<'JSON'
{
  "id": "demo",
  "version": "1.0.0",
  "display_name": "Demo",
  "manifest_sha256": "1111111111111111111111111111111111111111111111111111111111111111",
  "provenance": "manager",
  "protected": false,
  "removable": true,
  "requires_activation": false,
  "files": [],
  "services": ["tweaks-core.service"],
  "ui_contributions": [{
    "contract": "ui.contributions@1",
    "schema": 1,
    "host": "tweaks",
    "host_abi": "ui.host.tweaks@1",
    "package": "demo",
    "type": "control",
    "controls": [{
      "id": "demo.control",
      "kind": "toggle",
      "title": "Demo",
      "order": 10,
      "default": true,
      "apply": {"kind": "http", "service": "tweaks-core"}
    }]
  }]
}
JSON

echo "building scourge-pkg"
cd "$HERE"
"$CARGO" build -p scourged --bin scourge-pkg --locked >/dev/null
PKG="$CARGO_TARGET_DIR/debug/scourge-pkg"

DOC="$SCOURGE_ROOT/ui/registry/tweaks.json"
# The layout lane needs a captured OEM occupancy; this fixture has none, so it
# is activation-pending. The registry generation is committed before it and is
# what this test is about.
echo "publishing generation from one installed receipt"
"$PKG" layout --rebuild >/dev/null 2>&1 || true
FIRST=$(revision)
[ -f "$DOC" ] || { echo "FAIL: no registry document was published" >&2; exit 1; }
[ "$FIRST" -ge 1 ] || { echo "FAIL: no registry generation committed" >&2; exit 1; }

python3 "$ROOT/packages/common/ui_contributions.py" --registry "$DOC" \
    || { echo "FAIL: the validator rejected the manager-published document" >&2; exit 1; }
python3 - "$DOC" "$FIRST" <<'PY' || exit 1
import json, sys
document = json.load(open(sys.argv[1]))
generation = int(sys.argv[2])
assert document["state_revision"] == str(generation), document["state_revision"]
entry = document["descriptors"][0]
assert entry["owner"] == {
    "package": "demo",
    "manifest_sha256": "1" * 64,
    "generation": generation,
}, entry["owner"]
assert document["tombstones"] == [], document["tombstones"]
PY

echo "removing the receipt republished a tombstone"
rm "$SCOURGE_ROOT/state/installed/demo.json"
"$PKG" layout --rebuild >/dev/null 2>&1 || true
SECOND=$(revision)
[ "$SECOND" -gt "$FIRST" ] || { echo "FAIL: removal did not commit a generation" >&2; exit 1; }
python3 "$ROOT/packages/common/ui_contributions.py" --registry "$DOC" \
    || { echo "FAIL: the validator rejected the tombstone generation" >&2; exit 1; }
python3 - "$DOC" "$FIRST" "$SECOND" <<'PY' || exit 1
import json, sys
document = json.load(open(sys.argv[1]))
first, second = int(sys.argv[2]), int(sys.argv[3])
assert document["descriptors"] == [], document["descriptors"]
tombstone = document["tombstones"][0]
assert tombstone == {
    "host": "tweaks",
    "id": "demo.control",
    "prior_package": "demo",
    "prior_generation": first,
    "reason": "removed",
}, tombstone
assert second - first == 1, (first, second)
PY

echo "registry CLI reports the retired entry"
"$PKG" registry --json | python3 -c '
import json, sys
value = json.load(sys.stdin)
hosts = {host["host"]: host for host in value["hosts"]}
assert hosts["tweaks"]["entries"] == [], hosts["tweaks"]["entries"]
assert hosts["tweaks"]["tombstones"][0]["reason"] == "removed", hosts["tweaks"]
' || exit 1

echo "PASS: manager-published generations validate, and removal tombstones"
