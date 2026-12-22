#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Integration: detached package job survives the CLI, and the local root
# terminal backend opens/writes/reads/closes a real PTY.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
BIN="$HERE/out/bin"
[ -x "$BIN/scourge-pkg" ] || { echo "build the manager first" >&2; exit 1; }
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-jobs.XXXXXX")
trap 'kill ${JOBD_PID:-} ${TERM_PID:-} 2>/dev/null || true; rm -rf "$TMP"' EXIT
FS="$TMP/fs"; STATE="$TMP/state"
mkdir -p "$FS/etc" "$STATE"
printf 'new' > "$TMP/new.conf"
python3 - "$TMP/bundle" "$TMP/gates.json" "$TMP/new.conf" <<'PY'
import hashlib, json, os, sys
bundle, gates, data = sys.argv[1], sys.argv[2], open(sys.argv[3], "rb").read()
os.makedirs(os.path.join(bundle, "payload"), exist_ok=True)
open(os.path.join(bundle, "payload", "new"), "wb").write(data)
manifest = {
  "schema": 1, "id": "job-demo", "version": "1.0.0", "class": "app",
  "display_name": "Job demo", "firmware": ["TEST"], "arch": ["x86_64"],
  "manager_min": "0.7.0",
  "payload": [{"path": "new", "sha256": hashlib.sha256(data).hexdigest(), "size": len(data)}],
  "files": [{"payload": "new", "destination": "/etc/job-demo.conf",
             "sha256": hashlib.sha256(data).hexdigest(), "size": len(data),
             "mode": 420, "prior": {"kind": "absent"}}],
}
open(os.path.join(bundle, "manifest.json"), "w").write(json.dumps(manifest))
stock = b"0123456789ABCDEF"; patched = bytearray(stock); patched[4:7] = b"\x31\xc0\xc3"
g = {"schema": 1, "firmware": "TEST", "generated_by": "job-test",
     "binary_order": ["launcher"], "limits":
     {"max_payload_file_bytes": 1024, "max_total_backup_bytes": 4096, "free_space_margin_bytes": 0},
     "binaries": [{"kind": "launcher", "label": "Test", "path": "/app/bin/AppLauncher",
       "size": len(stock), "stock_sha256": hashlib.sha256(stock).hexdigest(),
       "patched_sha256": hashlib.sha256(patched).hexdigest(), "stub_hex": "31c0c3",
       "patches": [{"name": "p", "offset": 4, "expect_hex": stock[4:7].hex()}]}],
     "smack_permissive": {"script": "/etc/smack_setup.sh", "flag": "/etc/smack_permissive",
       "flag_text": "flag\n", "stock_sha256": None, "provisioned": False,
       "replacements": [{"label": "x", "old": "old", "new": "new"}]}}
open(gates, "w").write(json.dumps(g))
PY
export SCOURGE_ROOT="$STATE" SCOURGE_FS_ROOT="$FS" SCOURGE_GATES="$TMP/gates.json" SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
printf '{"gear":"P","known":true,"age_ms":0}\n' > "$STATE/vehicle.json"
PLAN=$("$BIN/scourge-pkg" plan "$TMP/bundle" --allow-unsigned --json)
WARN_ARGS=$(printf '%s' "$PLAN" | python3 -c '
import json, sys
doc = json.load(sys.stdin)
for warning in doc.get("warnings", []):
    if warning.get("accept_required"):
        # A coded hard warning is accepted by its stable code; the generated
        # ID stays the identity for warnings without a code.
        print("--accept-warning", warning.get("code") or warning["id"])
')
JOB=$("$BIN/scourge-pkg" apply-detached "$TMP/bundle" --approve --allow-unsigned --confirm-h1 $WARN_ARGS)
[ -n "$JOB" ]
rm -rf "$TMP/bundle"
"$BIN/scourged" serve --bind 127.0.0.1:18094 >"$TMP/serve.log" 2>&1 &
JOBD_PID=$!
for _ in $(seq 1 50); do curl -fsS http://127.0.0.1:18094/health >/dev/null 2>&1 && break; sleep 0.1; done
STATUS=""
for _ in $(seq 1 50); do
    STATUS=$("$BIN/scourge-pkg" job "$JOB" --json 2>/dev/null | python3 -c 'import json,sys; print(json.load(sys.stdin).get("status",""))' 2>/dev/null || true)
    [ "$STATUS" = ok ] && break
    [ "$STATUS" = failed ] && break
    sleep 0.1
done
[ "$STATUS" = ok ] || { cat "$TMP/serve.log"; exit 1; }
cmp -s "$FS/etc/job-demo.conf" "$TMP/new.conf"
echo "PASS: detached job completed under scourged"

PARK="$TMP/vehicle.json"
printf '{"gear":"P","known":true,"age_ms":0}\n' > "$PARK"

# The root shell gate is server-side: park_confirmed alone must never open a
# session. Refuse with 403 on missing, malformed, unknown, stale or non-P
# vehicle state, and on a missing acknowledgement.
expect_refused() {
    label=$1; port=$2; park=$3; body=${4:-'{"park_confirmed":true}'}
    "$BIN/scourge-term" --bind "127.0.0.1:$port" --state-root "$STATE" \
        --park-file "$park" >"$TMP/term-$label.log" 2>&1 &
    pid=$!
    up=0
    for _ in $(seq 1 50); do
        curl -fsS "http://127.0.0.1:$port/health" >/dev/null 2>&1 && { up=1; break; }
        sleep 0.1
    done
    if [ "$up" != 1 ]; then
        cat "$TMP/term-$label.log" >&2
        kill "$pid" 2>/dev/null || true
        exit 1
    fi
    code=$(curl -sS -o "$TMP/refused-$label.json" -w '%{http_code}' \
        -X POST "http://127.0.0.1:$port/open" -d "$body")
    kill "$pid" 2>/dev/null || true
    wait "$pid" 2>/dev/null || true
    [ "$code" = 403 ] || {
        echo "FAIL: $label expected 403, got $code" >&2
        cat "$TMP/refused-$label.json" >&2 2>/dev/null || true
        cat "$TMP/term-$label.log" >&2
        exit 1
    }
}

printf '{not json\n' > "$TMP/vehicle-malformed.json"
printf '{"gear":"P","known":false,"age_ms":0}\n' > "$TMP/vehicle-unknown.json"
printf '{"gear":"P","known":true,"age_ms":60000}\n' > "$TMP/vehicle-stale.json"
printf '{"gear":"D","known":true,"age_ms":0}\n' > "$TMP/vehicle-drive.json"
expect_refused missing 18096 "$TMP/no-such-vehicle.json"
expect_refused malformed 18097 "$TMP/vehicle-malformed.json"
expect_refused unknown 18098 "$TMP/vehicle-unknown.json"
expect_refused stale 18099 "$TMP/vehicle-stale.json"
expect_refused notp 18100 "$TMP/vehicle-drive.json"
expect_refused no-ack 18101 "$PARK" '{}'
echo "PASS: root terminal refuses a missing, malformed, unknown, stale or non-P vehicle state"

SCOURGE_PARK_FILE="$PARK" "$BIN/scourge-term" --bind 127.0.0.1:18095 \
    --state-root "$STATE" >"$TMP/term.log" 2>&1 &
TERM_PID=$!
for _ in $(seq 1 50); do curl -fsS http://127.0.0.1:18095/health >/dev/null 2>&1 && break; sleep 0.1; done
curl -fsS -X POST http://127.0.0.1:18095/open -d '{"park_confirmed":true}' >/dev/null
sleep 0.2
curl -fsS -X POST http://127.0.0.1:18095/input -d '{"data":"echo SCOURGE_TERM_OK\n"}' >/dev/null
OK=""
for _ in $(seq 1 50); do
    OUT=$(curl -fsS 'http://127.0.0.1:18095/output?since=0' | python3 -c 'import json,sys; print(json.load(sys.stdin).get("data",""))' 2>/dev/null || true)
    case "$OUT" in *SCOURGE_TERM_OK*) OK=1; break ;; esac
    sleep 0.1
done
[ "$OK" = 1 ] || { cat "$TMP/term.log"; exit 1; }
# /output must return the next cursor, so a poller that stores offset advances
# past the data instead of re-reading the whole buffer every poll. Poll at the
# returned offset until the shell settles (new prompt bytes may still arrive).
OFF=0
QUIET=0
for _ in $(seq 1 50); do
    RESP=$(curl -fsS "http://127.0.0.1:18095/output?since=$OFF")
    OFF=$(printf '%s' "$RESP" | python3 -c 'import json,sys; print(json.load(sys.stdin).get("offset",0))')
    LEN=$(printf '%s' "$RESP" | python3 -c 'import json,sys; print(len(json.load(sys.stdin).get("data","")))')
    if [ "$OFF" -gt 0 ] && [ "$LEN" -eq 0 ]; then QUIET=1; break; fi
    sleep 0.05
done
[ "$QUIET" = 1 ] || {
    echo "FAIL: terminal replayed data at its returned offset" >&2
    exit 1
}
echo "PASS: /output offset advances past returned data"
curl -fsS -X POST http://127.0.0.1:18095/close -d '{}' >/dev/null
echo "PASS: local root terminal opened, executed, and closed"
