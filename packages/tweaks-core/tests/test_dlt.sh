#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline DLT runtime-level test: fake dlt-control and synthetic DLT log
# records. No car, no root, no real/OEM logs.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
BIN="$ROOT/src/tweaks_core"
[ -x "$BIN" ] || make -C "$ROOT/src"
TMP=$(mktemp -d /tmp/tweaks-dlt-test.XXXXXX)
RW="$TMP/rw"
PORT=18096
PID=""
cleanup() {
    [ -z "$PID" ] || kill "$PID" 2>/dev/null || true
    [ -z "$PID" ] || wait "$PID" 2>/dev/null || true
    rm -rf "$TMP"
}
trap cleanup EXIT HUP INT TERM
mkdir -p "$RW" "$TMP/dltlogs" "$TMP/emptylogs"

cat > "$TMP/fake-wrandr" <<EOF
#!/bin/sh
echo "\$@" >> "$TMP/wrandr.log"
exit 0
EOF
chmod +x "$TMP/fake-wrandr"
cat > "$TMP/fake-dbus" <<EOF
#!/bin/sh
echo "\$*" >> "$TMP/dbus.log"
echo "method return"
exit 0
EOF
chmod +x "$TMP/fake-dbus"

cat > "$TMP/fake-dlt-control" <<EOF
#!/bin/sh
echo "\$*" >> "$TMP/dlt.log"
case " \$* " in
  *" -j "*) cat "$TMP/dlt-list.txt" ;;
esac
exit 0
EOF
chmod +x "$TMP/fake-dlt-control"

cat > "$TMP/dlt-list.txt" <<'EOF'
Get log info:
APID: SYS DLT System Manager
 MGR  3  0 Context of main dlt system manager
 AP2  5  1 Secondary context
APID: AP2 Navigation
 MAP  4  0 Map rendering context
EOF

# Synthesize DLT storage records (16-byte header DLT\x01 + message; length is
# big-endian at message+2; APID at +18..21; CTID at +22..25). 35 files: only
# the newest 32 are sampled; log 000 is deliberately older than the window.
python3 - "$TMP/dltlogs" <<'PY'
import struct
import sys
from pathlib import Path

root = Path(sys.argv[1])


def record(apid, ctid, length, nul=False):
    msg = bytearray(length)
    msg[2:4] = struct.pack(">H", length)
    pad = "\x00" if nul else " "
    msg[18:22] = (apid + pad * 4)[:4].encode("ascii")
    msg[22:26] = (ctid + pad * 4)[:4].encode("ascii")
    return b"DLT\x01" + b"\x00" * 12 + bytes(msg)


for index in range(35):
    path = root / ("20190101_%06d.dlt" % index)
    if index == 0:
        data = record("SYS", "MGR", 70)
    elif index == 30:
        data = (record("SYS", "MGR", 40) + record("AP2", "MAP", 30)
                + record("SYS", "MGR", 60, nul=True))
    elif index == 34:
        data = record("SYS", "MGR", 50) + record("SYS", "AP2", 80)
    else:
        data = record("AP2", "MAP", 30)
    path.write_bytes(data)
# Non-.dlt files must be ignored.
(root / "notes.txt").write_bytes(record("SYS", "MGR", 99))
PY

write_config() {
    cat > "$RW/config.conf" <<EOF
config_version=3
cluster_fix=0
infotainment_fix=0
wrandr_path=$TMP/fake-wrandr
persist_helper=$RW/missing-helper
dbus_send_path=$TMP/fake-dbus
dlt_control_path=$TMP/fake-dlt-control
dlt_log_dir=$1
EOF
}
write_config "$TMP/dltlogs"

start_daemon() {
    "$BIN" --rw-dir "$RW" --port "$PORT" --no-dbus >/dev/null 2>&1 &
    PID=$!
    i=0
    while [ "$i" -lt 40 ]; do
        if python3 -c "import urllib.request; urllib.request.urlopen('http://127.0.0.1:$PORT/status', timeout=1)" 2>/dev/null; then
            return 0
        fi
        i=$((i + 1))
        sleep 0.2
    done
    echo "daemon did not start" >&2
    return 1
}

stop_daemon() {
    [ -z "$PID" ] || kill "$PID" 2>/dev/null || true
    [ -z "$PID" ] || wait "$PID" 2>/dev/null || true
    PID=""
}

start_daemon

python3 - "$PORT" "$TMP/rw/config.conf" "$TMP/dlt.log" "$TMP/dlt-list.txt" <<'PY'
import json
import os
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

port, cfg, dltlog, dltlist = sys.argv[1:5]
base = "http://127.0.0.1:%s" % port


def get(path):
    return json.load(urllib.request.urlopen(base + path, timeout=5))


def post(control_id, params, rev):
    body = dict(params)
    body["state_revision"] = rev
    url = base + "/control/" + control_id + "?" + urllib.parse.urlencode(body)
    req = urllib.request.Request(url, method="POST")
    return json.load(urllib.request.urlopen(req, timeout=5))


def expect_rejected(control_id, params, rev):
    try:
        post(control_id, params, rev)
    except urllib.error.HTTPError as error:
        assert error.code == 400, (control_id, params, error.code)
    else:
        raise AssertionError("%s accepted invalid %r" % (control_id, params))


def calls():
    return open(dltlog).read().splitlines()


ctx = get("/control/dlt.context")
assert ctx["ok"] is True and ctx["id"] == "dlt.context", ctx
assert ctx["value"] == "SYS:MGR", ctx
ids = [option["id"] for option in ctx["options"]]
assert ids == ["SYS:MGR", "SYS:AP2", "AP2:MAP"], ids
labels = {option["id"]: option["label"] for option in ctx["options"]}
assert labels["SYS:MGR"] == "SYS:MGR — Context of main dlt system manager", labels
assert labels["AP2:MAP"] == "AP2:MAP — Map rendering context", labels
meta = ctx["metadata"]
assert "SYS:MGR" in meta and "Context of main dlt system manager" in meta, meta
assert "Level: Warning (3), trace: off" in meta, meta
assert "Log footprint: 150 B in 3 messages (32 files sampled)" in meta, meta
rev0 = ctx["state_revision"]

level = get("/control/dlt.level")
assert level["ok"] is True and level["value"] == 3, level
assert "options" not in level and "metadata" not in level, level
list_calls = [line for line in calls() if line == "-u -j localhost"]
assert len(list_calls) == 1, list_calls

changed = post("dlt.context", {"value": "SYS:AP2"}, rev0)
assert changed["status"] == "applied" and changed["value"] == "SYS:AP2", changed
assert changed["state_revision"] != rev0, changed
rev1 = changed["state_revision"]

ctx2 = get("/control/dlt.context")
assert ctx2["value"] == "SYS:AP2" and ctx2["state_revision"] == rev1, ctx2
meta2 = ctx2["metadata"]
assert "SYS:AP2" in meta2 and "Secondary context" in meta2, meta2
assert "Level: Debug (5), trace: on" in meta2, meta2
assert "Log footprint: 80 B in 1 messages (32 files sampled)" in meta2, meta2
assert get("/control/dlt.level")["value"] == 5

os.utime(cfg, (0, 0))
config_before = os.stat(cfg)
set_level = post("dlt.level", {"value": "4"}, rev1)
assert set_level["status"] == "applied" and set_level["value"] == 4, set_level
assert set_level["state_revision"] != rev1, set_level
rev2 = set_level["state_revision"]
assert any(line == "-u -l 4 -a SYS -c AP2 localhost" for line in calls()), calls()
config_after = os.stat(cfg)
assert config_after.st_mtime_ns == config_before.st_mtime_ns == 0, (
    config_after.st_mtime_ns, "DLT level set rewrote config.conf")
assert config_after.st_size == config_before.st_size
assert get("/control/dlt.level")["value"] == 4

unchanged = post("dlt.level", {"value": "4"}, rev2)
assert unchanged["status"] == "unchanged" and unchanged["value"] == 4, unchanged
assert unchanged["state_revision"] == rev2, unchanged

set_calls_before = sum(1 for line in calls() if " -l " in line)
for bad in ("7", "-1", "banana", ""):
    expect_rejected("dlt.level", {"value": bad}, rev2)
for bad in ("NOPE:NONE", "SYS:MAP", "none", ""):
    expect_rejected("dlt.context", {"value": bad}, rev2)
set_calls_after = sum(1 for line in calls() if " -l " in line)
assert set_calls_after == set_calls_before, "invalid level invoked dlt-control"
assert get("/control/dlt.context")["value"] == "SYS:AP2"
assert get("/control/dlt.context")["state_revision"] == rev2
try:
    post("dlt.context", {"value": "SYS:MGR"}, "stale")
except urllib.error.HTTPError as error:
    assert error.code == 409, error.code
else:
    raise AssertionError("stale revision accepted")

# Runtime loginfo cache expires after ~1.5 s; when the selected context
# vanishes from the live list, GET falls back to the first available one.
open(dltlist, "w").write(
    "Get log info:\n"
    "APID: SYS DLT System Manager\n"
    " MGR  3  0 Context of main dlt system manager\n"
    "APID: AP2 Navigation\n"
    " MAP  4  0 Map rendering context\n")
time.sleep(1.7)
fallback = get("/control/dlt.context")
assert fallback["value"] == "SYS:MGR", fallback
assert [o["id"] for o in fallback["options"]] == ["SYS:MGR", "AP2:MAP"], fallback
assert "Log footprint: 150 B in 3 messages (32 files sampled)" in fallback["metadata"], fallback["metadata"]
list_calls2 = [line for line in calls() if line == "-u -j localhost"]
assert len(list_calls2) > len(list_calls), list_calls2

# Select another context, then prove the selection is runtime-only: a daemon
# restart resets it to the first available context.
sel = post("dlt.context", {"value": "AP2:MAP"}, fallback["state_revision"])
assert sel["status"] == "applied" and sel["value"] == "AP2:MAP", sel
PY

stop_daemon
start_daemon

python3 - "$PORT" <<'PY'
import json
import sys
import urllib.request

base = "http://127.0.0.1:%s" % sys.argv[1]
ctx = json.load(urllib.request.urlopen(base + "/control/dlt.context", timeout=5))
assert ctx["value"] == "SYS:MGR", ctx
assert ctx["metadata"].startswith("SYS:MGR"), ctx
PY

# Offline logs absent: footprint says unavailable instead of guessing.
stop_daemon
write_config "$TMP/emptylogs"
start_daemon
python3 - "$PORT" <<'PY'
import json
import sys
import urllib.request

base = "http://127.0.0.1:%s" % sys.argv[1]
ctx = json.load(urllib.request.urlopen(base + "/control/dlt.context", timeout=5))
assert ctx["value"] == "SYS:MGR", ctx
assert "Log footprint: unavailable (no offline logs)" in ctx["metadata"], ctx["metadata"]
PY

# No live contexts: value is "none", options collapse to the fallback entry,
# and both writes are rejected.
stop_daemon
python3 - "$TMP/dlt-list.txt" <<'PY'
import sys
open(sys.argv[1], "w").write("Get log info:\n")
PY
start_daemon
python3 - "$PORT" <<'PY'
import json
import sys
import urllib.error
import urllib.parse
import urllib.request

port = sys.argv[1]
base = "http://127.0.0.1:%s" % port
ctx = json.load(urllib.request.urlopen(base + "/control/dlt.context", timeout=5))
assert ctx["value"] == "none", ctx
assert ctx["options"] == [{"id": "none", "label": "No DLT contexts"}], ctx
assert "No DLT contexts" in ctx["metadata"], ctx["metadata"]
level = json.load(urllib.request.urlopen(base + "/control/dlt.level", timeout=5))
assert level["value"] == 0, level
rev = ctx["state_revision"]
for control_id, value in (("dlt.level", "4"), ("dlt.context", "none")):
    url = (base + "/control/" + control_id + "?" +
           urllib.parse.urlencode({"value": value, "state_revision": rev}))
    try:
        urllib.request.urlopen(urllib.request.Request(url, method="POST"), timeout=5)
    except urllib.error.HTTPError as error:
        assert error.code == 400, (control_id, error.code)
    else:
        raise AssertionError(control_id + " accepted a write with no contexts")
PY

# Existing /control endpoints remain untouched.
python3 - "$PORT" <<'PY'
import json
import sys
import urllib.request

url = "http://127.0.0.1:%s/control/night-mode.cluster" % sys.argv[1]
doc = json.load(urllib.request.urlopen(url, timeout=5))
assert doc["ok"] is True, doc
PY
echo "PASS: DLT context selection, level set, metadata footprint and runtime-only behavior"
