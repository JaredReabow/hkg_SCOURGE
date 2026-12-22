#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline gate for the experimental AltUI host config writer.
# Compiles the C helper and proves loopback-only HTTP validation + atomic write.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/../.." && pwd)
WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-altui-configd.XXXXXX")
PID=
cleanup() {
    if [ -n "${PID:-}" ]; then
        kill "$PID" 2>/dev/null || true
        wait "$PID" 2>/dev/null || true
    fi
    rm -rf "$WORK"
}
trap cleanup EXIT HUP INT TERM
sh "$HERE/scripts/build_altui_configd.sh" "$WORK/altui-configd" >/dev/null
mkdir -p "$WORK/root"
"$WORK/altui-configd" --root "$WORK/root" --port 18095 >"$WORK/log" 2>&1 &
PID=$!
python3 - "$WORK/root" "$WORK/log" <<'PY'
import json
import pathlib
import sys
import time
import urllib.error
import urllib.request

root = pathlib.Path(sys.argv[1])
log_path = pathlib.Path(sys.argv[2])
base = "http://127.0.0.1:18095"
target = root / "ui" / "altui.json"
for _ in range(50):
    try:
        urllib.request.urlopen(base + "/health", timeout=0.2).read()
        break
    except Exception:
        time.sleep(0.1)
else:
    raise SystemExit("configd did not start: " + log_path.read_text())

def req(method, path, body=None, headers=None):
    data = body if isinstance(body, bytes) else (
        json.dumps(body).encode() if body is not None else None
    )
    hdrs = {"Content-Type": "application/json"}
    if headers:
        hdrs.update(headers)
    r = urllib.request.Request(base + path, data=data, method=method, headers=hdrs)
    try:
        with urllib.request.urlopen(r, timeout=3) as resp:
            return resp.status, resp.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()

status, text = req("GET", "/health")
assert status == 200 and json.loads(text)["ok"] is True, (status, text)

valid = {
    "schema": 1,
    "hidden": ["phone", "bluelink", "hyundai-live",
               "voice-memo", "notifications", "manual"],
    "order": [["ev", "map"], ["manual", "notifications"]],
}
status, text = req("POST", "/ui/altui", valid)
assert status == 200 and json.loads(text)["ok"] is True, (status, text)
raw = json.dumps(valid).encode()
assert target.read_bytes() == raw, target.read_text()
assert (target.stat().st_mode & 0o777) == 0o644
fingerprint = json.loads(text)["fingerprint"]
assert len(fingerprint) == 16 and all(c in "0123456789abcdef" for c in fingerprint)
assert not list(target.parent.glob(".altui.json.tmp.*")), "temp file left behind"
status, text = req("POST", "/ui/altui", valid, {"Content-Type": "text/plain"})
assert status == 415, (status, text)
status, text = req("POST", "/ui/altui", valid, {"Origin": "http://evil.example"})
assert status == 403, (status, text)
assert target.read_bytes() == raw

# Invalid documents are rejected and leave the previous good file untouched.
cases = [
    b"{bad",
    {"schema": 2, "hidden": []},
    {"schema": 1, "hidden": "phone"},
    {"schema": 1, "hidden": ["Phone!"]},
    {"schema": 1, "hidden": ["x"] * 65},
    {"schema": 1, "order": [[]]},
    {"schema": 1, "order": [[], [], []]},
    {"schema": 1, "order": [[], {"x": 1}]},
]
for payload in cases:
    status, text = req("POST", "/ui/altui", payload)
    assert status == 400, (payload, status, text)
    assert target.read_bytes() == raw, "invalid POST changed the config"

status, text = req("POST", "/ui/altui", b'{"schema":1} trailing')
assert status == 400, (status, text)
assert target.read_bytes() == raw
status, text = req("GET", "/ui/altui")
assert status == 405, (status, text)
status, text = req("POST", "/elsewhere", valid)
assert status == 404, (status, text)
status, text = req("POST", "/ui/altui", b" " * 17000)
assert status == 413, (status, text)
assert target.read_bytes() == raw

# Origin boundary: a loopback prefix with an attacker-controlled suffix must
# be refused, while exact loopback origins (with or without a port) pass.
for bad_origin in ("http://127.0.0.1.evil.example", "http://localhost.evil.example",
                   "https://127.0.0.1", "http://127.0.0.10"):
    status, text = req("POST", "/ui/altui", valid, {"Origin": bad_origin})
    assert status == 403, (bad_origin, status, text)
    assert target.read_bytes() == raw
for good_origin in ("http://127.0.0.1", "http://127.0.0.1:18095", "http://localhost",
                    "http://localhost:8105"):
    status, text = req("POST", "/ui/altui", valid, {"Origin": good_origin})
    assert status == 200, (good_origin, status, text)
assert target.read_bytes() == raw

# Escape parity with QML JSON.parse: escaped keys/tokens decode to the same
# characters, so the escaped and plain forms of a document are both accepted
# and round-trip to the same logical document.
escaped = (b'{"sche\\u006da":1,"hidden":["\\u0070hone"],'
           b'"order":[["e\\u0076","map"],[]]}')
status, text = req("POST", "/ui/altui", escaped)
assert status == 200, (status, text)
logical = json.loads(target.read_text())
assert logical == {"schema": 1, "hidden": ["phone"],
                   "order": [["ev", "map"], []]}, logical
status, text = req("POST", "/ui/altui",
                   {"schema": 1, "hidden": ["phone"], "order": [["ev", "map"], []]})
assert status == 200, (status, text)
assert json.loads(target.read_text()) == logical
# Control/quote escapes in an ignored field stay valid JSON and round-trip.
status, text = req("POST", "/ui/altui",
                   b'{"schema":1,"hidden":[],"note":"a\\nb\\t\\"q\\"\\u00e9","order":[[],[]]}')
assert status == 200, (status, text)
assert json.loads(target.read_text())["note"] == 'a\nb\t"q"\u00e9'
# Malformed escapes are rejected, matching JSON.parse.
for bad in (b'{"schema":1,"hidden":["\\u00zz"]}',
            b'{"schema":1,"hidden":["\\x"]}',
            b'{"schema":1,"hidden":["\\u12"]}'):
    status, text = req("POST", "/ui/altui", bad)
    assert status == 400, (bad, status, text)
# Supplementary code point via a valid surrogate pair round-trips; unpaired
# high/low surrogates and NUL escapes are rejected before C-string handling.
status, text = req(
    "POST", "/ui/altui",
    b'{"schema":1,"hidden":[],"note":"smile \\ud83d\\ude00","order":[[],[]]}')
assert status == 200, (status, text)
assert json.loads(target.read_text())["note"] == "smile \U0001f600"
for bad_surrogate in (
        b'{"schema":1,"hidden":[],"note":"\\ud800","order":[[],[]]}',
        b'{"schema":1,"hidden":[],"note":"\\udc00","order":[[],[]]}',
        b'{"schema":1,"hidden":[],"note":"\\ud83d\\u0041","order":[[],[]]}'):
    status, text = req("POST", "/ui/altui", bad_surrogate)
    assert status == 400, (bad_surrogate, status, text)
for bad_nul in (b'{"schema\\u0000x":1}',
                b'{"schema":1,"hidden":["phone\\u0000!"]}'):
    status, text = req("POST", "/ui/altui", bad_nul)
    assert status == 400, (bad_nul, status, text)
# configd validates strictly where QML fails open: a decoded control character
# is not a valid token character (JSON.parse would drop the unknown token).
status, text = req("POST", "/ui/altui", b'{"schema":1,"hidden":["ph\\none"]}')
assert status == 400, (status, text)
# Restore the reference document for the final state check.
status, text = req("POST", "/ui/altui", valid)
assert status == 200, (status, text)
assert target.read_bytes() == raw
print("PASS: altui-configd validates schema/tokens/bounds and writes atomically")
PY
