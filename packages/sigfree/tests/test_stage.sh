#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Exercise the root stage that installs the manager + sigfree without touching
# the host /etc or /rw_data (paths are redirected for the test).
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
PKG="$ROOT/packages/manager/out/bin/scourge-pkg"
[ -x "$PKG" ] || { echo "build the manager first" >&2; exit 1; }
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-stage.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
STAGE="$TMP/stage"
mkdir -p "$STAGE/payload/bin" "$STAGE/payload/systemd" "$TMP/fs/app/bin" "$TMP/fs/etc"
cp "$HERE/scripts/stage.sh" "$STAGE/stage.sh"
cp "$PKG" "$STAGE/payload/bin/scourge-pkg"
cp "$ROOT/packages/manager/release/systemd/scourged.service" "$STAGE/payload/systemd/"
cp "$ROOT/packages/manager/release/systemd/scourge-term.service" "$STAGE/payload/systemd/"
printf '0123456789ABCDEF' > "$TMP/fs/app/bin/AppLauncher"
printf 'echo Privileged\n' > "$TMP/fs/etc/smack_setup.sh"

python3 - "$STAGE/payload/update_gates.json" <<'PY'
import hashlib, json, sys
stock = b"0123456789ABCDEF"
patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
script_stock = b"echo Privileged\n"
script_patched = b"if [ -f /etc/smack_permissive ]; then printf '-' > /dev/null; fi\n"
g = {
  "schema": 1, "firmware": "TEST", "generated_by": "stage-test",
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

(
    cd "$STAGE"
    find payload -type f -print | LC_ALL=C sort | while IFS= read -r f; do
        md5sum "$f"
    done > manifest.md5
)

env -u SCOURGE_ROOT \
    SCOURGE_RW_BASE="$TMP/rw" SCOURGE_ETC_DIR="$TMP/etc" SCOURGE_BIN_DIR="$TMP/app/share/scourge/bin" \
    SCOURGE_FS_ROOT="$TMP/fs" SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1 \
    /bin/sh "$STAGE/stage.sh"

grep -qx 'status=OK' "$STAGE/run_stuff_result.txt"
[ -x "$TMP/app/share/scourge/bin/scourge-pkg" ]
[ -f "$TMP/app/share/scourge/update_gates.json" ]
[ -f "$TMP/etc/scourged.service" ]
[ -f "$TMP/etc/scourge-term.service" ]
python3 - "$TMP/fs" <<'PY'
import sys
from pathlib import Path
fs = Path(sys.argv[1])
stock = b"0123456789ABCDEF"; patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
assert (fs / "app/bin/AppLauncher").read_bytes() == bytes(patched)
assert (fs / "etc/smack_permissive").read_text() == "flag\n"
assert "smack_permissive" in (fs / "etc/smack_setup.sh").read_text()
print("PASS: stage installed the manager and applied sigfree")
PY
