#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# Host-side tests for the on-car scourge-shot CLI. A fake weston socket, a
# fake pidof and a fake weston-screenshooter keep this independent of a car.
set -eu

HERE=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
ROOT=$(CDPATH= cd -- "$HERE/.." && pwd)
CLI="$ROOT/payload/bin/scourge-shot"

TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-shot-test.XXXXXX")
trap 'rm -rf "$TMP"' EXIT

mkdir -p "$TMP/bin" "$TMP/run" "$TMP/out" "$TMP/cli-tmp" "$TMP/save"
python3 - "$TMP/run/wayland-0" <<'PY'
import socket
import sys
sock = socket.socket(socket.AF_UNIX, socket.SOCK_STREAM)
sock.bind(sys.argv[1])
sock.close()
PY

cat > "$TMP/bin/pidof" <<'EOF'
#!/bin/sh
echo 12345
EOF
cat > "$TMP/screenshooter" <<'EOF'
#!/bin/sh
set -u
case "${FAKE_SHOT_MODE:-ok}" in
    ok) cp "${FAKE_PNG:?}" "$1" ;;
    slow) sleep 0.2; cp "${FAKE_PNG:?}" "$1" ;;
    fail) echo "fake screenshooter failure" >&2; exit 7 ;;
    bad) printf 'not a png' > "$1" ;;
    hang) exec sleep 5 ;;
    hang-hard)
        exec python3 -c 'import os, signal, time; open(os.environ["FAKE_PID"], "w").write(str(os.getpid())); signal.signal(signal.SIGTERM, signal.SIG_IGN); time.sleep(30)'
        ;;
    *) echo "unknown fake mode" >&2; exit 9 ;;
esac
EOF
chmod 755 "$TMP/bin/pidof" "$TMP/screenshooter"

python3 - "$TMP/good.png" <<'PY'
import struct
import sys
import zlib


def chunk(kind: bytes, payload: bytes) -> bytes:
    return (struct.pack(">I", len(payload)) + kind + payload +
            struct.pack(">I", zlib.crc32(kind + payload) & 0xFFFFFFFF))


width, height = 2, 1
raw = b"\x00" + b"\xff\x00\x00" + b"\x00\xff\x00"
png = (b"\x89PNG\r\n\x1a\n" +
       chunk(b"IHDR", struct.pack(">IIBBBBB", width, height, 8, 2, 0, 0, 0)) +
       chunk(b"IDAT", zlib.compress(raw)) +
       chunk(b"IEND", b""))
open(sys.argv[1], "wb").write(png)
PY

export PATH="$TMP/bin:$PATH"
export FAKE_PNG="$TMP/good.png"
export FAKE_SHOT_MODE=ok
export TMPDIR="$TMP/cli-tmp"

run() {
    "$CLI" --runtime-dir "$TMP/run" --screenshooter "$TMP/screenshooter" \
        --save-dir "$TMP/save" "$@"
}

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

expect_rc() {
    expected=$1
    shift
    set +e
    "$@"
    actual=$?
    set -e
    [ "$actual" -eq "$expected" ] || fail "expected rc=$expected, got rc=$actual: $*"
}

# Version/help and usage rejections.
run --version | grep -qx "scourge-shot 0.2.1" || fail "version"
run --help | grep -q -- "--frames" || fail "help"
expect_rc 2 run --shots 0
expect_rc 2 run --shots 121
expect_rc 2 run --interval nope
expect_rc 2 run --interval 61
expect_rc 2 run --stdout --shots 2
expect_rc 2 run --frames --output "$TMP/out/x.png"
expect_rc 2 run --json --frames
expect_rc 2 run --output "$TMP/out/x.png" --check
expect_rc 2 run --check --shots 2
expect_rc 2 run --no-save --output "$TMP/out/x.png"
expect_rc 2 run --save-dir relative/path --frames
expect_rc 2 run --max-bytes nope

# Check reports the fake compositor/socket/shooter as healthy.
check=$(run --check)
printf '%s\n' "$check" | grep -qx "status=ok" || fail "check status"
printf '%s\n' "$check" | grep -qx "socket=present" || fail "check socket"
printf '%s\n' "$check" | grep -qx "save_dir=$TMP/save" || fail "check save_dir"
printf '%s\n' "$check" | grep -qx "save_dir_present=yes" || fail "check save dir"
printf '%s\n' "$check" | grep -qx "max_bytes=104857600" || fail "check max_bytes"
check_json=$(run --check --json)
printf '%s\n' "$check_json" | python3 -c '
import json, sys
data = json.load(sys.stdin)
assert data["ok"] is True, data
assert data["socket"] == "present", data
assert data["version"] == "0.2.1", data
' || fail "check json"

# A healthy custom runtime without the socket is a check failure (rc 3).
mkdir -p "$TMP/empty-run"
set +e
"$CLI" --check --runtime-dir "$TMP/empty-run" --screenshooter "$TMP/screenshooter" \
    --save-dir "$TMP/save" >"$TMP/check-empty.txt" 2>&1
rc=$?
set -e
[ "$rc" -eq 3 ] || fail "missing socket should be rc=3, got $rc"
grep -qx "socket=missing" "$TMP/check-empty.txt" || fail "missing socket text"

# Single capture, mode and dimensions.
run --output "$TMP/out/home.png" >/dev/null
[ -f "$TMP/out/home.png" ] || fail "single capture missing"
[ "$(stat -c '%a' "$TMP/out/home.png")" = 600 ] || fail "single capture mode"
python3 - "$TMP/out/home.png" <<'PY'
import struct
import sys
data = open(sys.argv[1], "rb").read()
assert data.startswith(b"\x89PNG\r\n\x1a\n")
assert data[12:16] == b"IHDR"
assert struct.unpack(">II", data[16:24]) == (2, 1)
PY

# JSON metadata.
run --output "$TMP/out/meta.png" --json >"$TMP/meta.json"
python3 - "$TMP/meta.json" "$TMP/out/meta.png" <<'PY'
import json
import sys
data = json.load(open(sys.argv[1]))
assert data["ok"] is True, data
frame = data["frames"][0]
assert frame["path"] == sys.argv[2], frame
assert (frame["width"], frame["height"]) == (2, 1), frame
assert frame["size"] > 0
PY

# No overwrite without --force; --force replaces a regular file; symlinks are
# never followed even with --force.
expect_rc 4 run --output "$TMP/out/home.png"
run --output "$TMP/out/home.png" --force >/dev/null
ln -s "$TMP/out/symlink-target.png" "$TMP/out/symlink.png"
expect_rc 4 run --output "$TMP/out/symlink.png" --force
[ ! -e "$TMP/out/symlink-target.png" ] || fail "symlink target was created"

# --force only replaces regular files; a FIFO must survive.
python3 - "$TMP/out/fifo.png" <<'PY'
import os
import sys
os.mkfifo(sys.argv[1])
PY
expect_rc 4 run --output "$TMP/out/fifo.png" --force
python3 - "$TMP/out/fifo.png" <<'PY'
import os
import stat
import sys
assert stat.S_ISFIFO(os.stat(sys.argv[1]).st_mode), "FIFO was replaced"
PY
rm -f "$TMP/out/fifo.png"

# JSON-bearing paths must not contain raw newlines.
nl_dest="$TMP/out/line"$'\n'"break.png"
expect_rc 2 run --output "$nl_dest" --json
[ ! -e "$nl_dest" ] || fail "newline output was created"

# A predictable sibling temp must never be followed. Recreate the old
# <dest>.tmp.<pid> name as a symlink while the CLI writes.
victim="$TMP/out/victim.txt"
printf 'ORIGINAL' > "$victim"
race_dest="$TMP/out/race.png"
FAKE_SHOT_MODE=slow "$CLI" --runtime-dir "$TMP/run" \
    --screenshooter "$TMP/screenshooter" --output "$race_dest" &
race_pid=$!
(
    end=$((SECONDS + 1))
    while [ "$SECONDS" -lt "$end" ]; do
        ln -sf "$victim" "$race_dest.tmp.$race_pid" 2>/dev/null || true
    done
) &
racer=$!
set +e
wait "$race_pid"
race_rc=$?
set -e
wait "$racer" 2>/dev/null || true
[ "$race_rc" -eq 0 ] || fail "symlink-race capture rc=$race_rc"
[ "$(cat "$victim")" = ORIGINAL ] || fail "predictable temp followed a symlink"
[ -f "$race_dest" ] && [ ! -L "$race_dest" ] || fail "race output is not a regular PNG"
rm -f "$race_dest.tmp.$race_pid"

# A screenshooter that ignores TERM must still be killed and reaped.
rm -f "$TMP/hang-hard.pid"
start=$(date +%s)
set +e
env FAKE_SHOT_MODE=hang-hard FAKE_PID="$TMP/hang-hard.pid" \
    "$CLI" --runtime-dir "$TMP/run" --screenshooter "$TMP/screenshooter" \
    --timeout 1 --output "$TMP/out/hang-hard.png" \
    >"$TMP/hang-hard.out" 2>"$TMP/hang-hard.err"
hang_rc=$?
set -e
end=$(date +%s)
[ "$hang_rc" -eq 3 ] || fail "hang-hard expected rc=3, got $hang_rc"
[ $((end - start)) -le 8 ] || fail "hang-hard exceeded the timeout bound"
grep -q "timed out" "$TMP/hang-hard.err" || fail "hang-hard did not report the timeout"
[ ! -e "$TMP/out/hang-hard.png" ] || fail "hang-hard wrote an output"
hang_pid=$(cat "$TMP/hang-hard.pid")
if kill -0 "$hang_pid" 2>/dev/null; then
    kill -9 "$hang_pid" 2>/dev/null || true
    fail "TERM-ignoring screenshooter survived"
fi

# Framed sequence.
run --frames --shots 2 --interval 0 >"$TMP/frames.bin"
python3 - "$TMP/frames.bin" <<'PY'
import sys
data = open(sys.argv[1], "rb").read()
pos = 0
frames = []
while pos < len(data):
    end = data.find(b"\n", pos)
    assert end > 0, data[pos:pos+80]
    line = data[pos:end].decode("ascii")
    parts = line.split()
    assert parts[0] == "SCOURGE_SHOT", line
    size = int(parts[2])
    payload = data[end + 1:end + 1 + size]
    assert len(payload) == size
    assert payload.startswith(b"\x89PNG\r\n\x1a\n")
    frames.append(payload)
    pos = end + 1 + size
assert len(frames) == 2, len(frames)
PY

# Raw stdout is exactly one PNG.
run --stdout >"$TMP/raw.png"
cmp "$TMP/raw.png" "$TMP/good.png" || fail "raw stdout differs"

# Framed streams save to the log_data-style directory unless --no-save.
stream_save="$TMP/stream-save"
mkdir -p "$stream_save"
run --save-dir "$stream_save" --frames --shots 2 --interval 0 \
    >"$TMP/saved-frames.bin"
saved_count=$(find "$stream_save" -maxdepth 1 -name 'scourge-shot-*.png' | wc -l)
[ "$saved_count" -eq 2 ] || fail "stream save count=$saved_count"
nosave="$TMP/nosave"
mkdir -p "$nosave"
run --save-dir "$nosave" --no-save --frames --shots 1 >/dev/null
[ -z "$(find "$nosave" -mindepth 1 -print -quit)" ] || fail "--no-save wrote files"

# 100 MiB-style pruning: oldest package PNGs go first.
rot="$TMP/rotate"
mkdir -p "$rot"
python3 - "$rot" <<'PY'
import os
import sys
import time
root = sys.argv[1]
now = time.time()
for index, name in enumerate((
        "scourge-shot-old-1.png",
        "scourge-shot-old-2.png",
        "scourge-shot-old-3.png")):
    path = os.path.join(root, name)
    with open(path, "wb") as handle:
        handle.write(b"x" * 1000)
    stamp = now - 100 + index
    os.utime(path, (stamp, stamp))
PY
run --save-dir "$rot" --max-bytes 2500 --frames --shots 1 >/dev/null
[ ! -e "$rot/scourge-shot-old-1.png" ] || fail "oldest screenshot was not pruned"
[ -e "$rot/scourge-shot-old-2.png" ] || fail "pruning removed too much"
[ -e "$rot/scourge-shot-old-3.png" ] || fail "pruning removed too much"
rot_count=$(find "$rot" -maxdepth 1 -name 'scourge-shot-*.png' | wc -l)
[ "$rot_count" -eq 3 ] || fail "rotation count=$rot_count"

# Even when a single new screenshot exceeds the cap, keep the new file.
rot_keep="$TMP/rotate-keep"
mkdir -p "$rot_keep"
run --save-dir "$rot_keep" --max-bytes 1 --frames --shots 1 >/dev/null
keep_count=$(find "$rot_keep" -maxdepth 1 -name 'scourge-shot-*.png' | wc -l)
[ "$keep_count" -eq 1 ] || fail "newest screenshot was not kept"

# Failure modes leave no output and no temporary directories behind.
expect_rc 3 env FAKE_SHOT_MODE=fail "$CLI" --runtime-dir "$TMP/run" \
    --screenshooter "$TMP/screenshooter" --output "$TMP/out/fail.png"
[ ! -e "$TMP/out/fail.png" ] || fail "failed capture wrote a file"
expect_rc 4 env FAKE_SHOT_MODE=bad "$CLI" --runtime-dir "$TMP/run" \
    --screenshooter "$TMP/screenshooter" --output "$TMP/out/bad.png"
[ ! -e "$TMP/out/bad.png" ] || fail "invalid PNG was installed"
expect_rc 3 env FAKE_SHOT_MODE=hang "$CLI" --runtime-dir "$TMP/run" \
    --screenshooter "$TMP/screenshooter" --timeout 1 --output "$TMP/out/hang.png"
[ ! -e "$TMP/out/hang.png" ] || fail "hung capture wrote a file"
[ -z "$(find "$TMP/cli-tmp" -mindepth 1 -print -quit)" ] || fail "temporary directories leaked"

echo "scourge-shot CLI tests: ok"
