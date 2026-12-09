#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end source client test against temporary local git repositories.
#
# Usage: sh packages/manager/tests/test_sources.sh [path-to-scourge-pkg]
# The binary defaults to the pinned host build tree. Nothing here reaches the
# network: every repository is a throwaway under $TMPDIR.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
BIN=${1:-"$ROOT/third_party/rust/build/manager-host/debug/scourge-pkg"}
[ -x "$BIN" ] || {
    echo "ERROR: scourge-pkg not found at $BIN" >&2
    echo "  Run: cd packages/manager && sh scripts/build.sh   (or cargo build)" >&2
    exit 1
}
command -v git >/dev/null 2>&1 || {
    echo "ERROR: git is required" >&2
    exit 1
}

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-sources-cli.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
STATE="$WORK/state-root"
export SCOURGE_ROOT="$STATE"
export GIT_CONFIG_NOSYSTEM=1
export GIT_CONFIG_GLOBAL=/dev/null
export GIT_AUTHOR_DATE=2026-01-01T00:00:00+0000
export GIT_COMMITTER_DATE=2026-01-01T00:00:00+0000

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
gitc() {
    repo=$1
    shift
    git -C "$repo" -c user.name='SCOURGE Test' -c user.email=test@example.invalid \
        -c commit.gpgsign=false -c tag.gpgsign=false "$@"
}
run() {
    # run <expected-exit> <args...>; captures stdout+stderr in $OUT
    expected=$1
    shift
    set +e
    OUT=$("$BIN" "$@" 2>&1)
    code=$?
    set -e
    [ "$code" = "$expected" ] || fail "$* exited $code (want $expected): $OUT"
}

REPO="$WORK/wifi"
mkdir -p "$REPO"
gitc "$REPO" init -q -b main
printf '{"schema":1,"id":"wifi","version":"1.2.1dev"}\n' > "$REPO/manifest.json"
gitc "$REPO" add -A
gitc "$REPO" commit -qm first
gitc "$REPO" tag -a v1.2.1 -m 'release 1.2.1'
FIRST=$(gitc "$REPO" rev-parse HEAD)

cat > "$WORK/index.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "wifi",
      "repo": "$REPO",
      "channel": "stable",
      "ref": {"kind": "tag", "name": "v1.2.1"}
    },
    {
      "id": "wifi",
      "repo": "$REPO",
      "channel": "dev",
      "ref": {"kind": "branch", "name": "main"}
    }
  ]
}
EOF

echo "== source add / list"
run 0 source add "$WORK/index.json"
grep -q '"schema": "scourge-index@1"' "$STATE/state/index.json" ||
    fail "the index document was not written"
run 0 source list
echo "$OUT" | grep -q 'wifi *stable *tag:v1.2.1' || fail "list did not show the stable source: $OUT"
echo "$OUT" | grep -q 'unpinned' || fail "list should start unpinned: $OUT"
# Adding the same entry twice is a no-op, and a conflicting one is refused.
run 0 source add "$WORK/index.json"
case "$OUT" in
    *"no change"*) ;;
    *) fail "a repeated add should be a no-op: $OUT" ;;
esac

echo "== source check: first pin"
set +e
OUT=$("$BIN" source check wifi 2>&1)
code=$?
set -e
[ "$code" = 10 ] || fail "check should report an update (exit 10), got $code: $OUT"
echo "$OUT" | grep -q 'first pin' || fail "check did not report a first pin: $OUT"
echo "$OUT" | grep -q 'repo-trust H1' || fail "check did not warn about repo trust: $OUT"

echo "== source switch: the repo-trust consent gate"
run 1 source switch wifi --ref tag:v1.2.1
echo "$OUT" | grep -q 'repo-trust (H1' || fail "switch did not refuse without consent: $OUT"
[ ! -f "$STATE/state/sources.lock" ] || fail "a refused switch wrote a lock"
run 0 source switch wifi --ref tag:v1.2.1 --allow-unsigned
echo "$OUT" | grep -q "pinned wifi stable at ${FIRST%"${FIRST#??????}"}" ||
    fail "switch did not pin the tag commit: $OUT"
grep -q '"trust":"unsigned:repo-trust"' "$STATE/audit/sources.jsonl" ||
    fail "the provenance trail did not record the trust decision"
PIN1=$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1]))["sources"][0]["pin_id"])' \
    "$STATE/state/sources.lock")

echo "== source check: no change"
run 0 source check wifi
echo "$OUT" | grep -q 'no change' || fail "check did not report no change: $OUT"

echo "== CAS: a stale expectation writes nothing"
BEFORE=$(sha256sum "$STATE/state/sources.lock")
run 1 source switch wifi --ref tag:v1.2.1 --expected-pin 0000000000000000000000000000000000000000000000000000000000000000
echo "$OUT" | grep -q 'pin-conflict' || fail "a stale expectation was not a conflict: $OUT"
AFTER=$(sha256sum "$STATE/state/sources.lock")
[ "$BEFORE" = "$AFTER" ] || fail "a conflicting switch changed the lock"

echo "== branch advance at the same manifest version"
run 0 source switch wifi --channel dev --ref branch:main
printf 'notes\n' > "$REPO/README.md"
gitc "$REPO" add -A
gitc "$REPO" commit -qm 'unrelated change'
SECOND=$(gitc "$REPO" rev-parse HEAD)
set +e
OUT=$("$BIN" source check wifi --channel dev 2>&1)
code=$?
set -e
[ "$code" = 10 ] || fail "branch advance should be an update, got $code: $OUT"
echo "$OUT" | grep -q 'same version 1.2.1dev' || fail "check did not report the same version: $OUT"
echo "$OUT" | grep -q "new commit ${FIRST%"${FIRST#??????}"}" ||
    fail "check did not name the old commit: $OUT"
run 0 source switch wifi --channel dev --ref branch:main
PIN2=$(python3 -c 'import json,sys
data = json.load(open(sys.argv[1]))
print([p["pin_id"] for p in data["sources"] if p["channel"] == "dev"][0])' \
    "$STATE/state/sources.lock")
[ "$PIN2" != "$PIN1" ] || fail "the dev pin did not move"

echo "== tag force-move needs fresh approval"
printf '{"schema":1,"id":"wifi","version":"1.2.1","note":"moved"}\n' > "$REPO/manifest.json"
gitc "$REPO" add -A
gitc "$REPO" commit -qm moved
gitc "$REPO" tag -f v1.2.1
set +e
OUT=$("$BIN" source check wifi 2>&1)
code=$?
set -e
[ "$code" = 10 ] || fail "a moved tag should be an update, got $code: $OUT"
echo "$OUT" | grep -q 'force-moved' || fail "check did not report a force-move: $OUT"
run 1 source switch wifi --ref tag:v1.2.1
echo "$OUT" | grep -q 'approval-required' || fail "a force-move was not gated: $OUT"
run 0 source switch wifi --ref tag:v1.2.1 --approve
echo "$OUT" | grep -q 'force-moved' || fail "the approved switch did not report the move: $OUT"

echo "== source reset"
run 0 source reset wifi
echo "$OUT" | grep -q 'no change' || fail "reset to the index default should be a no-change: $OUT"
grep -q '"requested_ref": "tag:v1.2.1"' "$STATE/state/sources.lock" ||
    fail "reset did not restore the index ref"

echo "== offline refuses a network source without a cache"
cat > "$WORK/remote.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "remote",
    "repo": "https://127.0.0.1:1/scourge/wifi",
    "channel": "stable",
    "ref": {"kind": "tag", "name": "v1.2.1"}
  }]
}
EOF
run 0 source add "$WORK/remote.json"
run 1 source check remote --offline
echo "$OUT" | grep -q 'offline:' || fail "offline did not refuse the network source: $OUT"
case "$OUT" in
    *"Connection refused"*|*"connect"*) fail "offline touched the network: $OUT" ;;
esac

echo "== offline uses a local path (USB mode)"
run 0 source check wifi --offline
echo "$OUT" | grep -q 'no change' || fail "offline local check failed: $OUT"

echo "PASS: scourge-pkg source add/list/check/switch/reset, CAS, approvals and offline"
