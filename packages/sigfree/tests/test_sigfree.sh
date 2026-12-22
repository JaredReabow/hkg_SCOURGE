#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end CLI test for the protected sigfree package.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
PKG="$ROOT/packages/manager/out/bin/scourge-pkg"
[ -x "$PKG" ] || { echo "build the manager first" >&2; exit 1; }
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-sigfree.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
FS="$TMP/fs"
STATE="$TMP/state"
mkdir -p "$FS/app/bin" "$FS/etc"
printf '0123456789ABCDEF' > "$FS/app/bin/AppLauncher"
printf 'echo Privileged\n' > "$FS/etc/smack_setup.sh"

python3 - "$TMP/gates.json" <<'PY'
import hashlib, json, sys
stock = b"0123456789ABCDEF"
patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
script_stock = b"echo Privileged\n"
script_patched = b"if [ -f /etc/smack_permissive ]; then printf '-' > /dev/null; fi\n"
g = {
  "schema": 1,
  "firmware": "TEST",
  "generated_by": "sigfree-test",
  "binary_order": ["launcher"],
  "binaries": [{
    "kind": "launcher", "label": "Test", "path": "/app/bin/AppLauncher",
    "size": len(stock),
    "stock_sha256": hashlib.sha256(stock).hexdigest(),
    "patched_sha256": hashlib.sha256(patched).hexdigest(),
    "stub_hex": "31c0c3",
    "patches": [{"name": "p", "offset": 4, "expect_hex": stock[4:7].hex()}],
  }],
  "smack_permissive": {
    "script": "/etc/smack_setup.sh", "flag": "/etc/smack_permissive",
    "flag_text": "flag\n", "stock_sha256": hashlib.sha256(script_stock).hexdigest(),
    "provisioned": True,
    "replacements": [{"label": "onlycap", "old": "echo Privileged\n", "new": script_patched.decode()}],
  },
  "limits": {"max_payload_file_bytes": 1024, "max_total_backup_bytes": 4096, "free_space_margin_bytes": 0},
}
open(sys.argv[1], "w").write(json.dumps(g))
PY

export SCOURGE_ROOT="$STATE" SCOURGE_FS_ROOT="$FS" SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
"$PKG" apply-builtin sigfree --approve --gates "$TMP/gates.json" > "$TMP/apply.json"
python3 - "$TMP/apply.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
assert r["status"] == "ok", r
assert r["package"] == "sigfree"
assert r["requires_reboot"] is True
PY
python3 - "$FS" <<'PY'
import hashlib, sys
from pathlib import Path
fs = Path(sys.argv[1])
stock = b"0123456789ABCDEF"
patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
assert (fs / "app/bin/AppLauncher").read_bytes() == bytes(patched)
assert (fs / "etc/smack_permissive").read_text() == "flag\n"
assert "smack_permissive" in (fs / "etc/smack_setup.sh").read_text()
print("PASS: sigfree patched both facets")
PY
# A build-5 unit already has both facets. An unprovisioned table must still
# no-op successfully instead of demanding the owner's stock tar again.
python3 - "$TMP/gates.json" "$TMP/gates-unprovisioned.json" <<'PY'
import json, sys
g = json.load(open(sys.argv[1]))
g["smack_permissive"]["provisioned"] = False
g["smack_permissive"]["stock_sha256"] = None
open(sys.argv[2], "w").write(json.dumps(g))
PY
"$PKG" apply-builtin sigfree --approve --gates "$TMP/gates-unprovisioned.json" > "$TMP/noop.json"
python3 - "$TMP/noop.json" <<'PY'
import json, sys
r = json.load(open(sys.argv[1]))
assert r["status"] == "ok", r
PY
"$PKG" verify sigfree --gates "$TMP/gates.json" > "$TMP/verify.txt"
grep -q 'ok' "$TMP/verify.txt"
if "$PKG" remove sigfree --approve > "$TMP/remove.txt" 2>&1; then
    echo "ERROR: protected package was removable" >&2; exit 1
fi
grep -qi 'protected' "$TMP/remove.txt"
echo "PASS: sigfree is protected and non-removable"
