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
# ---- issue #28: >96 contexts with max descriptions always yield valid JSON
# The list below exceeds DLT_MAX_CONTEXTS (96) while staying under the 16 KiB
# loginfo capture window, so the parser clamps at 96 contexts. Descriptions
# are max length and quote-heavy (worst-case JSON escaping), and each carries
# a multi-byte UTF-8 character straddling the 96-byte label cut: the options
# array must still be well-formed JSON (whole objects only, clean array
# close, no split UTF-8 sequence).
stop_daemon
python3 - "$TMP/dlt-list.txt" <<'PY'
import sys
lines = ["Get log info:"]
for i in range(102):
    apid = "%04d" % i
    ctid = '"%02d"' % (i % 100)
    desc = '"' * 95 + "\u00e9" + "B" * 40
    lines.append("APID:%s" % apid)
    lines.append("%s  3  0 %s" % (ctid, desc))
data = "\n".join(lines) + "\n"
assert len(data) <= 16383, len(data)
open(sys.argv[1], "w").write(data)
PY
start_daemon
python3 - "$PORT" <<'PY'
import json
import sys
import urllib.request

base = "http://127.0.0.1:%s" % sys.argv[1]
raw = urllib.request.urlopen(base + "/control/dlt.context", timeout=5).read()
doc = json.loads(raw)  # bytes: the strict UTF-8 decode must not raise
opts = doc["options"]
assert isinstance(opts, list) and len(opts) == 96, len(opts)
for o in opts:
    assert set(o) == {"id", "label"} and o["id"] and o["label"], o
ids = [o["id"] for o in opts]
assert len(set(ids)) == len(ids), "duplicate context ids"
assert all(o["label"].startswith(o["id"]) for o in opts)
assert not any(o["id"] == "__truncated__" for o in opts), "unexpected truncation"
print("stress options ok: %d contexts, %d response bytes" % (len(opts), len(raw)))
PY

# Exactly 96 contexts with maximum-length, backslash-heavy descriptions and
# valid multi-byte UTF-8 inside the label cut must stay intact (not stripped).
stop_daemon
python3 - "$TMP/dlt-list.txt" <<'PY'
import sys
lines = ["Get log info:"]
for i in range(96):
    apid = "%04d" % i
    ctid = '"%02d"' % (i % 100)
    desc = "\\" * 90 + "\u00e9" + "x" * 35
    lines.append("APID:%s" % apid)
    lines.append("%s  3  0 %s" % (ctid, desc))
data = "\n".join(lines) + "\n"
assert len(data) <= 16383, len(data)
open(sys.argv[1], "w").write(data)
PY
start_daemon
python3 - "$PORT" <<'PY'
import json
import sys
import urllib.request

base = "http://127.0.0.1:%s" % sys.argv[1]
raw = urllib.request.urlopen(base + "/control/dlt.context", timeout=5).read()
doc = json.loads(raw)
opts = doc["options"]
assert isinstance(opts, list) and len(opts) == 96, len(opts)
assert not any(o["id"] == "__truncated__" for o in opts), opts[-1]
for o in opts:
    assert set(o) == {"id", "label"} and o["id"] and o["label"], o
    assert "\u00e9" in o["label"], o
print("boundary options ok: %d contexts, %d response bytes" % (len(opts), len(raw)))
PY

# Direct boundary tests for dlt_build_options_json at small/truncating buffer
# sizes: every non-empty result must be valid JSON (whole objects only, clean
# array close, no split UTF-8) and never write past the requested size.
cat > "$TMP/options_boundary.c" <<'EOF'
#define main tweaks_core_program_main
#include "tweaks_core.c"
#undef main

int main(int argc, char **argv)
{
    if (argc < 2)
        return 2;
    const char *outdir = argv[1];
    dlt.valid = 1;
    dlt.loaded_ms = mono_ms();
    dlt.count = 96;
    memset(dlt.items, 0, sizeof(dlt.items));
    for (int i = 0; i < 96; i++) {
        char id[16], desc[DLT_DESC_LEN];
        memset(desc, 0, sizeof(desc));
        snprintf(id, sizeof(id), "%04d:%02d", i, i % 100);
        if (i == 0) {
            memset(desc, '"', 95);
            desc[95] = (char)0xC3; desc[96] = (char)0xA9;
            memset(desc + 97, 'B', 30);
        } else if (i == 1) {
            memset(desc, '\\', 127);
        } else if (i == 2) {
            memset(desc, 'A', 95);
            desc[95] = (char)0xF0; desc[96] = (char)0x9F;
            desc[97] = (char)0x98; desc[98] = (char)0x80;
        } else if (i == 3) {
            desc[0] = 'o'; desc[1] = 'k'; desc[2] = (char)0xFF;
        } else if (i == 4) {
            desc[0] = 'b'; desc[1] = 'a'; desc[2] = 'd';
            desc[3] = (char)0xE0; desc[4] = (char)0x80; desc[5] = (char)0x80;
        } else {
            for (int j = 0; j < 127; j++)
                desc[j] = (j % 3 == 0) ? '"' : ((j % 3 == 1) ? '\\' : 'x');
        }
        snprintf(dlt.items[i].id, sizeof(dlt.items[i].id), "%s", id);
        snprintf(dlt.items[i].desc, sizeof(dlt.items[i].desc), "%s", desc);
        dlt.items[i].level = 4;
    }
    char big[65536];
    dlt_build_options_json(big, sizeof(big));
    size_t full_len = strlen(big);
    dlt.count = 1;
    dlt_build_options_json(big, sizeof(big));
    size_t single_len = strlen(big);
    dlt.count = 96;
    size_t sizes[] = {
        0, 1, 2, 3, 4, 5, 8, 16, 32, 64, 128, 256, 512, 1024, 2048,
        4096, 8192, single_len - 1, single_len, single_len + 1,
        full_len - 1, full_len, full_len + 1, 65536
    };
    char path[512];
    for (size_t k = 0; k < sizeof(sizes) / sizeof(sizes[0]); k++) {
        size_t sz = sizes[k];
        char buf[65536 + 64];
        memset(buf, 0xAA, sizeof(buf));
        dlt_build_options_json(buf, sz);
        for (size_t q = sz; q < sizeof(buf); q++)
            if ((unsigned char)buf[q] != 0xAA)
                return 10;
        snprintf(path, sizeof(path), "%s/size-%zu.bin", outdir, sz);
        FILE *f = fopen(path, "wb");
        if (!f)
            return 11;
        if (sz)
            fwrite(buf, 1, strnlen(buf, sz), f);
        fclose(f);
    }
    dlt.count = 0;
    size_t zero_sizes[] = {0, 1, 2, 3, 16, 40, 41, 42, 64};
    for (size_t k = 0; k < sizeof(zero_sizes) / sizeof(zero_sizes[0]); k++) {
        size_t sz = zero_sizes[k];
        char buf[128];
        memset(buf, 0xAA, sizeof(buf));
        dlt_build_options_json(buf, sz);
        for (size_t q = sz; q < sizeof(buf); q++)
            if ((unsigned char)buf[q] != 0xAA)
                return 12;
        snprintf(path, sizeof(path), "%s/zero-%zu.bin", outdir, sz);
        FILE *f = fopen(path, "wb");
        if (!f)
            return 13;
        if (sz)
            fwrite(buf, 1, strnlen(buf, sz), f);
        fclose(f);
    }
    printf("boundary lengths full=%zu single=%zu\n", full_len, single_len);
    return 0;
}
EOF
BOUND="$TMP/options_boundary"
"${CC:-cc}" -O0 -I"$ROOT/src" -DTWEAKS_BUILD_ID='"test"' \
    -o "$BOUND" "$TMP/options_boundary.c"
mkdir -p "$TMP/boundary-out"
"$BOUND" "$TMP/boundary-out"
python3 - "$TMP/boundary-out" <<'PY'
import glob
import json
import os
import sys

outdir = sys.argv[1]
seen = {}
for path in sorted(glob.glob(os.path.join(outdir, "*.bin"))):
    name = os.path.basename(path)
    raw = open(path, "rb").read()
    prefix, size = name[:-4].split("-")
    size = int(size)
    if size < 3:
        assert raw == b"", (name, raw)
        continue
    doc = json.loads(raw)
    assert isinstance(doc, list), (name, doc)
    ids = []
    for item in doc:
        assert set(item) == {"id", "label"}, (name, item)
        assert isinstance(item["id"], str) and item["id"], (name, item)
        assert isinstance(item["label"], str) and item["label"], (name, item)
        ids.append(item["id"])
    assert len(ids) == len(set(ids)), (name, ids)
    if prefix == "zero":
        assert doc == [] or doc == [{"id": "none", "label": "No DLT contexts"}], (name, doc)
    else:
        markers = [item for item in doc if item["id"] == "__truncated__"]
        assert len(markers) <= 1, (name, doc)
        if markers:
            assert doc[-1] is markers[0], (name, doc)
            assert markers[0]["label"].endswith("more contexts not shown"), markers
    seen[name] = len(doc)
assert seen.get("size-65536.bin") == 96, seen
assert seen.get("zero-64.bin") == 1, seen
assert seen.get("zero-3.bin") == 0, seen
assert seen.get("zero-41.bin") == 0, seen
assert seen.get("zero-42.bin") == 1, seen
print("direct boundary JSON ok: %d buffers" % len(seen))
PY

echo "PASS: DLT context selection, level set, metadata footprint and runtime-only behavior"
