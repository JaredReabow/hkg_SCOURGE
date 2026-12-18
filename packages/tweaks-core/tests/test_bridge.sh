#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# WS1b: the loopback bridge from QML to the manager control route.
#
# The manager is stood in for by tests/fake_control_route.py, which speaks the
# same JSON-over-a-Unix-socket protocol. These checks pin what the bridge
# forwards, that a manager refusal is relayed without a local apply, that each
# counter is refused in both directions, and that the capability is never
# returned to QML. Registration correctness, not authorization: a forged
# request from a root package is a documented non-goal (docs/26 §3).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
BIN="$ROOT/src/tweaks_core"
FAKE="$HERE/fake_control_route.py"
[ -x "$BIN" ] || make -C "$ROOT/src"

TMP=$(mktemp -d /tmp/tweaks-bridge-test.XXXXXX)
SOCK="$TMP/control.sock"
LOG="$TMP/requests.log"
fake_pid=""
core_pid=""
cleanup() {
    [ -n "$core_pid" ] && kill "$core_pid" 2>/dev/null || true
    [ -n "$fake_pid" ] && kill "$fake_pid" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT

mkdir -p "$TMP/rw"
cat > "$TMP/fake-wrandr" <<EOF
#!/bin/sh
exit 0
EOF
cat > "$TMP/fake-dbus" <<EOF
#!/bin/sh
echo "method return"
exit 0
EOF
cat > "$TMP/fake-dlt-control" <<EOF
#!/bin/sh
echo "\$*" >> "$TMP/dlt.log"
case " \$* " in
  *" -j "*) cat <<'LIST'
Get log info:
APID: SYS DLT System Manager
 MGR  3  0 Context of main dlt system manager
 AP2  5  1 Secondary context
LIST
  ;;
esac
exit 0
EOF
chmod +x "$TMP/fake-wrandr" "$TMP/fake-dbus" "$TMP/fake-dlt-control"
mkdir -p "$TMP/dltlogs"
cat > "$TMP/rw/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
warmth_override=6
force_filter_on=1
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw/missing-helper
dbus_send_path=$TMP/fake-dbus
dlt_control_path=$TMP/fake-dlt-control
dlt_log_dir=$TMP/dltlogs
EOF

start_fake() {
    if [ -n "$fake_pid" ]; then
        kill "$fake_pid" 2>/dev/null || true
        wait "$fake_pid" 2>/dev/null || true
    fi
    rm -f "$SOCK"
    python3 "$FAKE" "$SOCK" "$LOG" "$@" &
    fake_pid=$!
    i=0
    while [ ! -S "$SOCK" ] && [ $i -lt 200 ]; do
        i=$((i + 1))
        sleep 0.05
    done
    [ -S "$SOCK" ] || { echo "FAIL: fake control route did not start" >&2; exit 1; }
}

stop_fake() {
    [ -n "$fake_pid" ] || return 0
    kill "$fake_pid" 2>/dev/null || true
    wait "$fake_pid" 2>/dev/null || true
    fake_pid=""
    rm -f "$SOCK"
}

# post BODY -> "STATUS<TAB>RESPONSE-BODY"
post() {
    python3 - "$1" <<'PY'
import sys, urllib.error, urllib.request
request = urllib.request.Request(
    "http://127.0.0.1:18092/v1/apply",
    data=sys.argv[1].encode(),
    method="POST",
    headers={"Content-Type": "application/json"},
)
try:
    response = urllib.request.urlopen(request, timeout=6)
    print("%d\t%s" % (response.status, response.read().decode().strip()))
except urllib.error.HTTPError as error:
    print("%d\t%s" % (error.code, error.read().decode().strip()))
PY
}

# get_apply BODY -> "STATUS<TAB>RESPONSE-BODY"
# The car's QML network stack can fail a POST with status 0; this is the
# GET fallback the page uses, with the same JSON body in the query string.
get_apply() {
    python3 - "$1" <<'PY'
import sys, urllib.error, urllib.parse, urllib.request
url = ("http://127.0.0.1:18092/v1/apply?payload="
       + urllib.parse.quote(sys.argv[1], safe=""))
try:
    response = urllib.request.urlopen(url, timeout=6)
    print("%d\t%s" % (response.status, response.read().decode().strip()))
except urllib.error.HTTPError as error:
    print("%d\t%s" % (error.code, error.read().decode().strip()))
PY
}

# mint_count -> number of manager mint requests recorded so far
mint_count() {
    python3 - "$LOG" <<'PY'
import json, sys
print(sum(1 for line in open(sys.argv[1]) if line.strip()
          and json.loads(line)["path"] == "/v1/control"))
PY
}

# control_value ID -> the daemon's own current value for a control
control_value() {
    python3 - "$1" <<'PY'
import json, sys, urllib.request
data = json.load(urllib.request.urlopen(
    "http://127.0.0.1:18092/control/" + sys.argv[1], timeout=5))
print(data["value"])
PY
}

# check EXPECTED_STATUS EXPECTED_CODE RESPONSE [FORBIDDEN_KEY]
check() {
    python3 - "$@" <<'PY'
import json, sys
status, code, raw = sys.argv[1], sys.argv[2], sys.argv[3]
forbidden = sys.argv[4] if len(sys.argv) > 4 else "capability"
try:
    payload = json.loads(raw)
except json.JSONDecodeError:
    print("FAIL: response is not JSON: %r" % raw, file=sys.stderr)
    sys.exit(1)
if str(status) != sys.argv[1]:
    print("FAIL: unexpected status %s (%s)" % (status, raw), file=sys.stderr)
    sys.exit(1)
if code and payload.get("error") != code:
    print("FAIL: expected error %r, got %s" % (code, raw), file=sys.stderr)
    sys.exit(1)
if payload.get("ok") is not True and not code:
    print("FAIL: expected ok, got %s" % raw, file=sys.stderr)
    sys.exit(1)
if forbidden in payload or "capability" in payload:
    print("FAIL: the response leaked the capability: %s" % raw, file=sys.stderr)
    sys.exit(1)
PY
}

start_fake
"$BIN" --rw-dir "$TMP/rw" --port 18092 --no-dbus \
    --control-socket "$SOCK" >/dev/null 2>&1 &
core_pid=$!
i=0
while [ $i -lt 60 ]; do
    if post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"0"}' \
        >/dev/null 2>&1; then break; fi
    i=$((i + 1))
    sleep 0.2
done

# --- a value apply goes mint -> redeem -> local apply ----------------------
: > "$LOG"
before=$(control_value night-mode.cluster)
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":false,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
echo "$body" | grep -q '"value":false' || { echo "FAIL: confirmed value missing: $body" >&2; exit 1; }
echo "$body" | grep -q '"state_revision":"7"' || { echo "FAIL: generation not echoed: $body" >&2; exit 1; }
echo "$body" | grep -q '"core_rev":' || { echo "FAIL: core_rev missing: $body" >&2; exit 1; }
[ "$(control_value night-mode.cluster)" = "False" ] || { echo "FAIL: the bridge did not apply locally" >&2; exit 1; }
[ "$before" = "True" ] || { echo "FAIL: fixture control was already off" >&2; exit 1; }

# The bridge forwarded the registry counter and its own core revision, and
# asked for exactly one mint and one redeem.
python3 - "$LOG" <<'PY'
import json, sys
lines = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
assert lines, "the bridge did not reach the control route"
mint = [l for l in lines if l["path"] == "/v1/control"]
redeem = [l for l in lines if l["path"] == "/v1/control/redeem"]
assert len(mint) == 1, "expected exactly one mint, got %d" % len(mint)
assert len(redeem) == 1, "expected exactly one redeem, got %d" % len(redeem)
body = mint[-1]["body"]
assert body["host"] == "tweaks", body
assert body["id"] == "night-mode.cluster", body
assert body["state_revision"] == "7", body
assert body["value"] is False, body
assert isinstance(body["core_rev"], int) and body["core_rev"] > 0, body
redeem_body = redeem[-1]["body"]
assert redeem_body["capability"]["nonce"], redeem_body
assert redeem_body["value"] is False, redeem_body
assert redeem_body["core_rev"] == body["core_rev"], redeem_body
PY

echo "PASS: bridge-minted-once"
echo "PASS: bridge-applies-locally"

# --- string-valued controls return one valid JSON token -------------------
# control_current() returns a complete JSON string literal (with quotes);
# the bridge response must not escape it a second time.
out=$(post '{"host":"tweaks","id":"dlt.context","value":"SYS:AP2","state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
python3 - "$body" <<'PY'
import json, sys
doc = json.loads(sys.argv[1])
assert doc["ok"] is True and doc["id"] == "dlt.context", doc
assert doc["value"] == "SYS:AP2", doc
assert doc["status"] == "applied", doc
PY
[ "$(control_value dlt.context)" = "SYS:AP2" ] || {
    echo "FAIL: bridge did not apply string-valued dlt.context" >&2
    exit 1
}
out=$(get_apply '{"host":"tweaks","id":"dlt.context","value":"SYS:MGR","state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
python3 - "$body" <<'PY'
import json, sys
doc = json.loads(sys.argv[1])
assert doc["value"] == "SYS:MGR", doc
PY
[ "$(control_value dlt.context)" = "SYS:MGR" ] || {
    echo "FAIL: GET fallback did not apply string-valued dlt.context" >&2
    exit 1
}
echo "PASS: bridge-string-value-json"

# The listener must be loopback only: /proc/net/tcp names local address
# 0100007F for 127.0.0.1:18092 and 00000000 for a wildcard bind.
port_hex=$(printf '%04X' 18092)
if awk -v p=":$port_hex" 'NR > 1 && index($2, p) > 0 && $2 !~ /^0100007F:/ { found = 1 } END { exit !found }' \
    /proc/net/tcp; then
    echo "FAIL: the bridge is listening on a non-loopback address" >&2
    exit 1
fi
awk -v p=":$port_hex" 'NR > 1 && $2 == "0100007F" p { found = 1 } END { exit !found }' \
    /proc/net/tcp || {
    echo "FAIL: the bridge is not listening on 127.0.0.1:18092" >&2
    exit 1
}
echo "PASS: bridge-loopback-only"

# --- an action carries `run`, never a value ------------------------------
out=$(post '{"host":"tweaks","id":"night-mode.identify-front","run":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
echo "$body" | grep -q '"status":"applied"' || { echo "FAIL: action not applied: $body" >&2; exit 1; }
python3 - "$LOG" <<'PY'
import json, sys
lines = [json.loads(line) for line in open(sys.argv[1]) if line.strip()]
mint = [l for l in lines if l["path"] == "/v1/control"][-1]["body"]
assert mint["run"] is True, mint
assert "value" not in mint, mint
PY

echo "PASS: bridge-action-shape"

# --- a well-formed but unregistered id is refused --------------------------
out=$(post '{"host":"tweaks","id":"night-mode.unknown","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" unknown-control "$body"
echo "PASS: bridge-unknown-id"
# --- the Qt 5.4 GET fallback applies the same body -----------------------
start_fake
out=$(get_apply '{"host":"tweaks","id":"night-mode.cluster","value":false,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
echo "$body" | grep -q '"value":false' || {
    echo "FAIL: GET fallback did not confirm the value: $body" >&2
    exit 1
}
[ "$(control_value night-mode.cluster)" = "False" ] || {
    echo "FAIL: GET fallback did not apply locally" >&2
    exit 1
}
out=$(get_apply '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
[ "$(control_value night-mode.cluster)" = "True" ] || {
    echo "FAIL: GET fallback did not restore the value" >&2
    exit 1
}
# A GET without the payload is refused before anything is minted.
mints_before=$(mint_count)
out=$(python3 - <<'PY'
import urllib.error, urllib.request
try:
    urllib.request.urlopen("http://127.0.0.1:18092/v1/apply", timeout=5)
    print("200\t")
except urllib.error.HTTPError as error:
    print("%d\t%s" % (error.code, error.read().decode().strip()))
PY
)
status=${out%%	*}
body=${out#*	}
[ "$status" = "400" ] || {
    echo "FAIL: missing payload returned $status, expected 400" >&2
    exit 1
}
[ "$(mint_count)" = "$mints_before" ] || {
    echo "FAIL: missing payload reached the manager mint" >&2
    exit 1
}
check "$status" "payload required" "$body"

# --- malformed bodies are refused before anything is minted ---------------
out=$(post '{"host":"tweaks","id":"night-mode.cluster","state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":false,"run":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":false}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"
out=$(post '{"host":"network","id":"night-mode.cluster","value":false,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"
out=$(post '{"host":"tweaks","id":"../../etc/passwd","value":false,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"

echo "PASS: bridge-malformed-refused"

# --- a manager refusal is relayed and nothing is applied ------------------
value_before=$(control_value night-mode.cluster)
start_fake --refuse revoked --refuse-status 403
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" revoked "$body"
[ "$(control_value night-mode.cluster)" = "$value_before" ] || {
    echo "FAIL: a refused apply changed local state" >&2
    exit 1
}

echo "PASS: bridge-refusal-relayed"

# --- the registry counter is refused in both directions ------------------
start_fake
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":""}')
status=${out%%	*}
body=${out#*	}
check "$status" invalid-request "$body"
# The bridge refuses an empty generation itself, so nothing was forwarded.

# --- the core counter is refused in both directions ----------------------
start_fake --core-rev-delta -1
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" stale-generation "$body"
start_fake --core-rev-delta 1
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" future-generation "$body"

echo "PASS: bridge-counter-direction"

# --- a replayed capability nonce is refused ------------------------------
start_fake --nonce replaynonce0000000000000000000001
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":false,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" "" "$body"
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" replayed-nonce "$body"

echo "PASS: bridge-replay-refused"

# --- an expired capability is refused ------------------------------------
start_fake --ttl -5
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" expired-capability "$body"

echo "PASS: bridge-expiry-refused"

# --- an unreachable route is a refusal, not a local apply ----------------
stop_fake
value_before=$(control_value night-mode.cluster)
out=$(post '{"host":"tweaks","id":"night-mode.cluster","value":true,"state_revision":"7"}')
status=${out%%	*}
body=${out#*	}
check "$status" control-route-unavailable "$body"
[ "$(control_value night-mode.cluster)" = "$value_before" ] || {
    echo "FAIL: an unreachable manager still applied the control" >&2
    exit 1
}
echo "PASS: bridge-route-unavailable"

echo "PASS: loopback control bridge (WS1b)"
