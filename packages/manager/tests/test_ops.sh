#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end test for `scourge-pkg audit` (WS5, first slice).
#
# Usage: sh packages/manager/tests/test_ops.sh [scourge-pkg]
#
# Offline only: every root is a throwaway under $TMPDIR, driven through
# SCOURGE_ROOT and SCOURGE_FS_ROOT. The trail is seeded by hand so the reader's
# malformed-line count and its read-only contract are the subject, not a
# transaction.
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

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-ops.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
export SCOURGE_ROOT="$WORK/rw_data/scourge"
export SCOURGE_FS_ROOT="$WORK"
TRAIL="$SCOURGE_ROOT/audit/events.jsonl"
STATUS="$SCOURGE_ROOT/state/audit.status"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
run() {
    # run <expected-exit> <args...>; captures stdout+stderr in $OUT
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
reject() {
    if printf '%s\n' "$OUT" | grep -qF -- "$1"; then
        fail "unexpected '$1' in: $OUT"
    fi
}

echo "== an absent trail is an empty trail, and reading never writes one"
run 0 audit
expect "count=0 valid=0 skipped=0 status=ok"
[ ! -e "$TRAIL" ] || fail "audit created $TRAIL"
[ ! -e "$SCOURGE_ROOT/state/audit" ] || fail "audit created the state directory"

echo "== malformed lines are counted, not fatal"
mkdir -p "$(dirname "$TRAIL")"
cat >"$TRAIL" <<'JSONL'
{"schema":1,"time":1700000000,"actor":"scourge-pkg","operation":"apply","package":"demo","result":"pending","phase":"intent","transaction":"demo-1"}
{"time":1700000001,"actor":"scourge-pkg","operation":"apply","package":"demo","result":"applied","phase":"outcome","transaction":"demo-1"}
{not json
{"time":1700000002,"actor":"scourge-pkg","operation":"apply","package":"demo"}
JSONL
before=$(sha256sum "$TRAIL" | cut -d' ' -f1)
run 0 audit
expect "count=2 valid=2 skipped=2 status=ok"
expect "intent scourge-pkg apply demo txn=demo-1"
expect "warning: skipped 2 malformed line(s)"
after=$(sha256sum "$TRAIL" | cut -d' ' -f1)
[ "$before" = "$after" ] || fail "audit rewrote the trail"

echo "== --json carries the same counts"
run 0 audit --json
printf '%s' "$OUT" | python3 -c 'import json, sys
document = json.load(sys.stdin)
assert document["count"] == 2, document
assert document["valid"] == 2, document
assert document["skipped"] == 2, document
assert document["status"] == "ok", document
assert document["events"][0]["phase"] == "intent", document
assert document["events"][1]["phase"] == "outcome", document
assert document["interrupted"] == [], document
'

echo "== --limit keeps the newest tail"
run 0 audit --limit 1
expect "count=1 valid=2 skipped=2"
run 0 audit --limit 1 --json
printf '%s' "$OUT" | python3 -c 'import json, sys
document = json.load(sys.stdin)
assert document["count"] == 1, document
assert document["events"][0]["transaction"] == "demo-1", document
'

echo "== an intent with no outcome reads as interrupted"
cat >"$TRAIL" <<'JSONL'
{"schema":1,"time":1700000000,"actor":"scourge-pkg","operation":"apply","package":"demo","result":"pending","phase":"intent","transaction":"demo-2"}
JSONL
run 0 audit --json
printf '%s' "$OUT" | python3 -c 'import json, sys
document = json.load(sys.stdin)
assert document["interrupted"] == ["demo-2"], document
'

echo "== a degraded trail is reported by audit and by self status"
run 0 self status
expect "audit=ok"
mkdir -p "$(dirname "$STATUS")"
cat >"$STATUS" <<'JSON'
{"status":"degraded","transaction":"demo-3","reason":"cannot open events.jsonl","at":1700000003}
JSON
run 0 audit
expect "status=degraded"
expect "degraded_transaction=demo-3"
expect "degraded_reason=cannot open events.jsonl"
run 0 self status
expect "audit=degraded"
expect "audit_transaction=demo-3"
rm -f "$STATUS"

echo "== a bad --limit is refused"
run 1 audit --limit nope
expect "--limit must be a non-negative integer"

echo "PASS: audit reads, counts and never writes"
