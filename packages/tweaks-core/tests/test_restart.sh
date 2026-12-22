#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# The owner requires Tweaks controls to remain usable while moving. This test
# intentionally runs without a vehicle.json and proves value/action writes are
# accepted, then that state_revision is persisted across a restart.
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$ROOT/src/tweaks_core"
TMP=$(mktemp -d /tmp/tweaks-core-restart.XXXXXX)
RW="$TMP/rw"
PORT=18094
PID=""
cleanup() { [ -z "$PID" ] || kill "$PID" 2>/dev/null || true; rm -rf "$TMP"; }
trap cleanup EXIT
start() {
    "$BIN" --rw-dir "$RW" --port "$PORT" --no-dbus >/dev/null 2>&1 &
    PID=$!
    i=0
    while [ "$i" -lt 30 ]; do
        if python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$PORT/status', timeout=1)" 2>/dev/null; then return 0; fi
        i=$((i+1)); sleep 0.2
    done
    echo "daemon did not start" >&2; return 1
}
revision() { python3 -c "import json,urllib.request; print(json.load(urllib.request.urlopen('http://127.0.0.1:$PORT/control/night-mode.cluster', timeout=3))['state_revision'])"; }
start
rev1=$(revision)
python3 - "$PORT" "$rev1" <<'PY'
import json
import sys
import urllib.request

port, rev = sys.argv[1], sys.argv[2]
req = urllib.request.Request(
    f"http://127.0.0.1:{port}/control/night-mode.cluster"
    f"?value=0&state_revision={rev}", method="POST")
d = json.load(urllib.request.urlopen(req, timeout=3))
assert d["status"] == "applied" and d["value"] is False, d
rev = d["state_revision"]
req = urllib.request.Request(
    f"http://127.0.0.1:{port}/control/night-mode.identify-front"
    f"?run=1&state_revision={rev}", method="POST")
d = json.load(urllib.request.urlopen(req, timeout=3))
assert d["status"] == "applied", d
PY
rev1=$(revision)
[ "$(cat "$RW/state_revision" 2>/dev/null | tr -d '[:space:]')" = "$rev1" ] || { echo "state_revision is not persisted after write" >&2; exit 1; }
kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""
sleep 1
start
rev2=$(revision)
[ "$rev1" != "$rev2" ] || { echo "state_revision did not advance across restart: $rev1" >&2; exit 1; }
echo "PASS: Tweaks writes while moving; state_revision advances across restart ($rev1 -> $rev2)"
