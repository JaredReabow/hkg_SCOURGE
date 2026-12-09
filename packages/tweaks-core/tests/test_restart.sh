#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
set -eu
ROOT=$(cd "$(dirname "$0")/.." && pwd)
BIN="$ROOT/src/tweaks_core"
TMP=$(mktemp -d /tmp/tweaks-core-restart.XXXXXX)
RW="$TMP/rw"
export SCOURGE_VEHICLE="$TMP/vehicle.json"
printf '%s\n' '{"gear":"P","known":true,"age_ms":0}' > "$SCOURGE_VEHICLE"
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
printf '%s\n' '{"gear":"D","known":true,"age_ms":0}' > "$SCOURGE_VEHICLE"
python3 - "$PORT" <<'PY'
import sys
import urllib.error
import urllib.request

port = sys.argv[1]
try:
    urllib.request.urlopen(urllib.request.Request(
        f"http://127.0.0.1:{port}/control/night-mode.cluster"
        "?value=0&state_revision=1", method="POST"), timeout=3)
except urllib.error.HTTPError as error:
    assert error.code == 423, error.code
else:
    raise SystemExit("driving control write was not refused")
PY
for bad in \
    '{"gear":"P","known":true,"age_ms":null}' \
    '{"gear":"P","known":true,"age_ms":"abc"}' \
    '{"gear":"P","known":true,"age_ms":0} trailing' \
    '{"gear":"P","known":true,"known":true,"age_ms":0}'; do
    printf '%s\n' "$bad" > "$SCOURGE_VEHICLE"
    python3 - "$PORT" <<'PY'
import sys
import urllib.error
import urllib.request

port = sys.argv[1]
try:
    urllib.request.urlopen(urllib.request.Request(
        f"http://127.0.0.1:{port}/control/night-mode.cluster"
        "?value=0&state_revision=1", method="POST"), timeout=3)
except urllib.error.HTTPError as error:
    assert error.code == 423, error.code
else:
    raise SystemExit("malformed vehicle state was accepted")
PY
done
printf '%s\n' '{"gear":"D","known":true,"age_ms":0}' > "$SCOURGE_VEHICLE"
python3 - "$PORT" <<'PY'
import sys
import urllib.error
import urllib.request

port = sys.argv[1]
for route in ("/restore", "/identify"):
    try:
        urllib.request.urlopen(urllib.request.Request(
            f"http://127.0.0.1:{port}{route}", method="POST"), timeout=3)
    except urllib.error.HTTPError as error:
        assert error.code == 423, (route, error.code)
    else:
        raise SystemExit(f"driving {route} was not refused")
PY
printf '%s\n' '{"gear":"P","known":true,"age_ms":0}' > "$SCOURGE_VEHICLE"
python3 -c "import urllib.request; urllib.request.urlopen(urllib.request.Request('http://127.0.0.1:$PORT/control/night-mode.cluster?value=0&state_revision=$rev1', method='POST'), timeout=3)"
rev1=$(revision)
[ "$(cat "$RW/state_revision" 2>/dev/null | tr -d '[:space:]')" = "$rev1" ] || { echo "state_revision is not persisted after write" >&2; exit 1; }
kill "$PID" 2>/dev/null || true
wait "$PID" 2>/dev/null || true
PID=""
sleep 1
start
rev2=$(revision)
[ "$rev1" != "$rev2" ] || { echo "state_revision did not advance across restart: $rev1" >&2; exit 1; }
echo "PASS: state_revision advances across restart ($rev1 -> $rev2)"
