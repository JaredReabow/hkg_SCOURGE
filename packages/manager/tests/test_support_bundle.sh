#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end test for `scourge-pkg support bundle` (WS5, first slice).
#
# Usage: sh packages/manager/tests/test_support_bundle.sh [scourge-pkg]
#
# Offline only: the root is a throwaway under $TMPDIR. The point of the test is
# the shape of the archive, not what the car reports: seeded owner data, a
# Wi-Fi passphrase, a token and an SSH key must stay out of it, the member list
# must be the allowlist, and an over-cap bundle must fail loudly.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
BIN=${1:-"$ROOT/third_party/rust/build/manager-host/debug/scourge-pkg"}
[ -x "$BIN" ] || {
    echo "ERROR: scourge-pkg not found at $BIN" >&2
    echo "  Run: cd packages/manager && sh scripts/test.sh   (or cargo build)" >&2
    exit 1
}
command -v python3 >/dev/null 2>&1 || { echo "ERROR: python3 is required" >&2; exit 1; }
command -v tar >/dev/null 2>&1 || { echo "ERROR: tar is required" >&2; exit 1; }

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-bundle.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
export SCOURGE_ROOT="$WORK/rw_data/scourge"
export SCOURGE_FS_ROOT="$WORK"
STATE="$SCOURGE_ROOT/state"
ALLOWLIST="audit.json bundle.json health.json manifests.json netpolicy.json packages.json receipt.json recovery.json self-status.json ss.txt"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
run() {
    expected=$1
    shift
    set +e
    OUT=$("$BIN" "$@" 2>&1)
    code=$?
    set -e
    [ "$code" = "$expected" ] || fail "scourge-pkg $* exited $code (want $expected): $OUT"
}
expect() {
    printf '%s\n' "$OUT" | grep -qF -- "$1" || fail "missing '$1' in: $OUT"
}

echo "== seed owner data and secrets the bundle must never carry"
mkdir -p "$SCOURGE_ROOT/data" "$SCOURGE_ROOT/logs" "$SCOURGE_ROOT/trust" \
    "$SCOURGE_ROOT/audit" "$STATE/receipts" "$STATE/manager"
printf 'OWNER-PRIVATE-NOTE\n' >"$SCOURGE_ROOT/data/owner.txt"
printf '{"package_mode":"root","wifi_passphrase":"WIFI-PASSPHRASE-SECRET"}\n' >"$SCOURGE_ROOT/config.json"
printf 'TOKEN-SECRET log line\n' >"$SCOURGE_ROOT/logs/scourged.log"
printf 'SSH-PRIVATE-KEY\n' >"$SCOURGE_ROOT/trust/id_ed25519"
printf 'lock-owner token=TOKEN-SECRET ssh=/etc/dropbear/dropbear_ed25519_host_key\n' >"$SCOURGE_ROOT/audit/lock.log"
cat >"$STATE/receipts/last.json" <<'JSON'
{"status":"ok","package":"demo","version":"1.0.0","transaction":"demo-1","action":"apply","finished_at":1}
JSON
cat >"$STATE/manager/degraded.json" <<'JSON'
{"schema":1,"generation":"0.7.0+build-a","reason":"three boots without a healthy generation","boot_id":"boot-1","attempts":3,"at":2}
JSON

echo "== a bundle is written from the allowlist"
OUTFILE="$WORK/bundle.tar.gz"
run 0 support bundle --out "$OUTFILE"
expect "bundle=$OUTFILE"
expect "entries=10"
[ -f "$OUTFILE" ] || fail "no bundle at $OUTFILE"

echo "== every member is on the allowlist, and nothing else is present"
tar -tzf "$OUTFILE" >"$WORK/members.txt" || fail "the archive is not a readable tar.gz"
python3 - "$WORK/members.txt" "$ALLOWLIST" <<'PY'
import sys
members = [line.strip() for line in open(sys.argv[1]) if line.strip()]
allowlist = set(sys.argv[2].split())
assert members, "an empty archive is not a bundle"
assert len(members) == len(set(members)), members
for name in members:
    assert name in allowlist, f"{name} is not allowlisted"
for required in ("health.json", "audit.json", "recovery.json", "ss.txt"):
    assert required in members, (required, members)
PY

echo "== no seeded secret reached the archive or its members"
mkdir "$WORK/extracted"
tar -xzf "$OUTFILE" -C "$WORK/extracted" || fail "the archive does not extract"
for secret in OWNER-PRIVATE-NOTE WIFI-PASSPHRASE-SECRET TOKEN-SECRET SSH-PRIVATE-KEY id_ed25519; do
    if grep -rqF -- "$secret" "$WORK/extracted"; then
        fail "$secret reached a bundle member"
    fi
    if grep -qF -- "$secret" "$OUTFILE"; then
        fail "$secret reached the archive bytes"
    fi
done
grep -qF -- "owner data" "$WORK/extracted/bundle.json" || fail "the manifest does not name its exclusions"
python3 - "$WORK/extracted/recovery.json" <<'PY'
import json, sys
document = json.load(open(sys.argv[1]))
assert document["degraded"]["reason"] == "three boots without a healthy generation", document
PY

echo "== an output path inside owner data is refused with its reason"
run 1 support bundle --out "$SCOURGE_ROOT/data/bundle.tar.gz"
expect "excluded"
[ ! -e "$SCOURGE_ROOT/data/bundle.tar.gz" ] || fail "a refused bundle was written into owner data"

echo "== an over-cap bundle fails loudly and leaves nothing"
mkdir -p "$SCOURGE_ROOT/audit"
python3 - "$SCOURGE_ROOT/audit/events.jsonl" <<'PY'
import json, sys
with open(sys.argv[1], "w") as handle:
    for index in range(200):
        handle.write(json.dumps({
            "schema": 1, "time": index, "actor": "scourge-pkg", "operation": "apply",
            "package": "demo", "result": "applied", "phase": "outcome",
            "transaction": f"txn-{index}", "detail": "x" * 65536,
        }) + "\n")
PY
run 1 support bundle --out "$WORK/too-big.tar.gz"
expect "8388608-byte cap"
[ ! -e "$WORK/too-big.tar.gz" ] || fail "a refused bundle left a file behind"

echo "PASS: allowlisted bundle, no owner data, over-cap refused"
