#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end source client test against temporary local git repositories.
#
# Usage: sh packages/manager/tests/test_sources.sh [path-to-scourge-pkg]
# The binary defaults to the pinned host build tree. Nothing here reaches the
# network: every repository is a throwaway under $TMPDIR, and the one loopback
# HTTP server exists only to prove that an `http://` asset URL is refused before
# it is contacted (its request log must stay empty).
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

echo "== release asset from --media verifies its digest before it pins"
mkdir -p "$WORK/assets"
printf 'release asset bytes\n' > "$WORK/assets/wifi-1.2.1.scpkg"
ASSET_SHA=$(sha256sum "$WORK/assets/wifi-1.2.1.scpkg" | cut -d' ' -f1)
cat > "$WORK/media.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "media-asset",
    "repo": "$REPO",
    "channel": "stable",
    "ref": {"kind": "asset", "name": "v1.2.1"},
    "asset": {"name": "wifi-1.2.1.scpkg", "sha256": "$ASSET_SHA"}
  }]
}
EOF
run 0 source add "$WORK/media.json"
set +e
OUT=$("$BIN" source check media-asset --media "$WORK/assets" 2>&1)
code=$?
set -e
[ "$code" = 10 ] || fail "a media asset should be a first pin (10), got $code: $OUT"
echo "$OUT" | grep -q 'first pin' || fail "check did not report a first pin: $OUT"
run 0 source switch media-asset --ref asset:v1.2.1 --allow-unsigned --media "$WORK/assets"
grep -q "$ASSET_SHA" "$STATE/state/sources.lock" ||
    fail "the verified artifact digest was not pinned"
# The bytes on the medium are no longer the pinned bytes: a stop, not a re-pin.
printf 'tampered\n' >> "$WORK/assets/wifi-1.2.1.scpkg"
run 1 source check media-asset --media "$WORK/assets"
echo "$OUT" | grep -q 'asset-digest:' || fail "a tampered asset was not a digest stop: $OUT"

echo "== an http:// asset origin is refused with the scheme named, before any request"
cat > "$WORK/http-server.py" <<'PYEOF'
import http.server, sys

port_file, log_file = sys.argv[1], sys.argv[2]


class Handler(http.server.BaseHTTPRequestHandler):
    def log_message(self, *args):
        pass

    def do_GET(self):
        with open(log_file, 'a') as handle:
            handle.write(self.path + "\n")
        self.send_response(200)
        self.send_header('Content-Length', '0')
        self.end_headers()


server = http.server.ThreadingHTTPServer(('127.0.0.1', 0), Handler)
with open(port_file, 'w') as handle:
    handle.write(str(server.server_address[1]))
server.serve_forever()
PYEOF
python3 "$WORK/http-server.py" "$WORK/http.port" "$WORK/http.log" &
HTTP_PID=$!
trap 'kill "$HTTP_PID" 2>/dev/null; rm -rf "$WORK"' EXIT INT TERM
i=0
while [ ! -s "$WORK/http.port" ] && [ "$i" -lt 200 ]; do
    i=$((i + 1))
    sleep 0.05
done
HTTP_PORT=$(cat "$WORK/http.port")
cat > "$WORK/http.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "http-asset",
    "repo": "http://127.0.0.1:$HTTP_PORT/scourge/wifi",
    "channel": "stable",
    "ref": {"kind": "asset", "name": "v1.2.1"},
    "asset": {"name": "wifi-1.2.1.scpkg", "sha256": "$ASSET_SHA"}
  }]
}
EOF
run 0 source add "$WORK/http.json"
run 1 source check http-asset
echo "$OUT" | grep -q 'asset-scheme:' || fail "an http origin was not refused by scheme: $OUT"
echo "$OUT" | grep -q '`http`' || fail "the refusal did not name the scheme: $OUT"
[ ! -s "$WORK/http.log" ] || fail "an http asset URL was requested: $(cat "$WORK/http.log")"

echo "== --offline never touches the network for a release asset"
cat > "$WORK/net-asset.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "net-asset",
    "repo": "https://127.0.0.1:1/scourge/wifi",
    "channel": "stable",
    "ref": {"kind": "asset", "name": "v1.2.1"},
    "asset": {"name": "wifi-1.2.1.scpkg", "sha256": "$ASSET_SHA"}
  }]
}
EOF
run 0 source add "$WORK/net-asset.json"
run 1 source check net-asset --offline
echo "$OUT" | grep -q 'offline:' || fail "offline did not refuse the network asset: $OUT"
case "$OUT" in
    *"Connection refused"*|*connect*) fail "offline reached the network: $OUT" ;;
esac

echo "== unknown id, wrong channel and unknown channel are distinct refusals"
run 1 source check nosuch
echo "$OUT" | grep -q 'index: `nosuch` is not indexed' ||
    fail "an unknown id was not named as unindexed: $OUT"
echo "PASS: an unknown id is refused as unindexed (exit 1)"
run 1 source check media-asset --channel dev
echo "$OUT" | grep -q 'has no dev source (indexed channels: stable)' ||
    fail "a missing channel did not name the indexed channels: $OUT"
echo "PASS: a missing channel is refused and names the indexed channels"
run 1 source check wifi --channel beta
echo "$OUT" | grep -q 'channel: unknown channel `beta`' ||
    fail "an unknown channel value was not refused: $OUT"
echo "PASS: an unknown channel value is refused"

echo "== a refused git scheme is a hard failure, not an update"
cat > "$WORK/gitproto.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "proto",
    "repo": "git://127.0.0.1:1/scourge/wifi",
    "channel": "stable",
    "ref": {"kind": "tag", "name": "v1.2.1"}
  }]
}
EOF
run 0 source add "$WORK/gitproto.json"
run 1 source check proto --timeout 5
case "$OUT" in
    *"fetch:"*"transport 'git' not allowed"*) ;;
    *) fail "a git:// source was not refused by the protocol allowlist: $OUT" ;;
esac
if grep -q '"id": "proto"' "$STATE/state/sources.lock"; then
    fail "a refused scheme was pinned"
fi
echo "PASS: git:// is refused by GIT_ALLOW_PROTOCOL (ssh:https) with no fallback transport"

echo "== exit 10 (update available) is distinguishable from exit 1 (hard failure)"
gitc "$REPO" commit -q --allow-empty -m "unrelated commit"
set +e
OUT=$("$BIN" source check wifi --channel dev 2>&1)
code=$?
set -e
[ "$code" = 10 ] || fail "an update available should exit 10, got $code: $OUT"
case "$OUT" in
    *"update available"*) ;;
    *) fail "exit 10 did not report an update: $OUT" ;;
esac
run 1 source check remote --timeout 5
case "$OUT" in
    *"fetch:"*) ;;
    *) fail "a hard failure did not name fetch: $OUT" ;;
esac
case "$OUT" in
    *"update available"*) fail "a hard failure read as an update: $OUT" ;;
esac
echo "PASS: exit 10 = update available, exit 1 = hard failure (fetch:), neither is the other"

echo "== private SSH: the invocation is recorded and hardened"
git clone -q --bare "$REPO" "$WORK/git-bare/wifi.git"
mkdir -p "$WORK/bin"
cat > "$WORK/bin/ssh" <<'SSHEOF'
#!/bin/sh
# Stand-in for ssh: record the command line git is about to run, then (when
# asked) serve the git service from the local bare repository. No server, no
# host key and no key material are involved.
{
    printf 'argv: %s\n' "$*"
    printf 'env GIT_SSH_COMMAND=%s\n' "${GIT_SSH_COMMAND-<unset>}"
    printf 'env GIT_ALLOW_PROTOCOL=%s\n' "${GIT_ALLOW_PROTOCOL-<unset>}"
    printf 'env GIT_TERMINAL_PROMPT=%s\n' "${GIT_TERMINAL_PROMPT-<unset>}"
    printf 'env GIT_ASKPASS=%s\n' "${GIT_ASKPASS-<unset>}"
} >> "$SSH_LOG"
[ "${SCOURGE_TEST_SSH_SERVE:-0}" = 1 ] || exit 255
while [ "$#" -gt 0 ]; do
    case "$1" in
        -o|-p|-l|-i|-F) shift 2 ;;
        -*) shift ;;
        *) shift; break ;;
    esac
done
exec sh -c "$*"
SSHEOF
chmod +x "$WORK/bin/ssh"
SSH_LOG="$WORK/ssh.log"
export SSH_LOG
PATH="$WORK/bin:$PATH"
export PATH
# An ambient wrapper that would weaken host-key checking: the manager must
# replace it rather than use it.
GIT_SSH_COMMAND='ssh -o StrictHostKeyChecking=no'
export GIT_SSH_COMMAND
SCOURGE_TEST_SSH_SERVE=1
export SCOURGE_TEST_SSH_SERVE
cat > "$WORK/ssh.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "ssh-wifi",
    "repo": "ssh://git@localhost$WORK/git-bare/wifi.git",
    "channel": "stable",
    "ref": {"kind": "tag", "name": "v1.2.1"}
  }]
}
EOF
run 0 source add "$WORK/ssh.json"
run 10 source check ssh-wifi
run 0 source switch ssh-wifi --ref tag:v1.2.1 --allow-unsigned
[ -s "$SSH_LOG" ] || fail "the ssh invocation was not recorded"
SSH_LOG_TEXT=$(cat "$SSH_LOG")
case "$SSH_LOG_TEXT" in
    *"argv: -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0"*) ;;
    *) fail "the ssh command line is not the hardened one: $SSH_LOG_TEXT" ;;
esac
case "$SSH_LOG_TEXT" in
    *"StrictHostKeyChecking=no"*) fail "host-key checking was disabled: $SSH_LOG_TEXT" ;;
    *"StrictHostKeyChecking=accept-new"*) fail "host-key checking was relaxed: $SSH_LOG_TEXT" ;;
    *"UserKnownHostsFile=/dev/null"*) fail "the known-hosts file was redirected: $SSH_LOG_TEXT" ;;
esac
case "$SSH_LOG_TEXT" in
    *" -i "*|*"IdentityFile"*|*"PRIVATE KEY"*|*"sshpass"*) \
        fail "an identity file or key material is on the command line: $SSH_LOG_TEXT" ;;
esac
case "$SSH_LOG_TEXT" in
    *"ProxyCommand"*) fail "the ssh invocation was routed: $SSH_LOG_TEXT" ;;
esac
for expected in \
    'env GIT_ALLOW_PROTOCOL=ssh:https' \
    'env GIT_TERMINAL_PROMPT=0' \
    'env GIT_ASKPASS=/bin/false' \
    'env GIT_SSH_COMMAND=ssh -o BatchMode=yes -o StrictHostKeyChecking=yes -o NumberOfPasswordPrompts=0'
do
    case "$SSH_LOG_TEXT" in
        *"$expected"*) ;;
        *) fail "git was not given `$expected`: $SSH_LOG_TEXT" ;;
    esac
done
SSH_PINNED=$(python3 -c 'import json,sys
data = json.load(open(sys.argv[1]))
print([p["resolved_commit"] for p in data["sources"] if p["id"] == "ssh-wifi"][0])' \
    "$STATE/state/sources.lock")
SSH_TAG=$(gitc "$WORK/git-bare/wifi.git" rev-parse 'v1.2.1^{commit}')
[ "$SSH_PINNED" = "$SSH_TAG" ] ||
    fail "the ssh pin is $SSH_PINNED, not the tag commit $SSH_TAG"
if grep -Eqi 'password=|secret|PRIVATE KEY|IdentityFile' \
    "$STATE/state/sources.lock" "$STATE/audit/sources.jsonl"; then
    fail "a credential reached the pin or the provenance trail"
fi
echo "PASS: the private SSH fetch records the hardened invocation, pins the tag commit and stores no credential"

echo "== an unreachable SSH endpoint fails hard and never falls back to https"
SSH_LINES=$(wc -l < "$SSH_LOG")
LOCK_BEFORE=$(sha256sum "$STATE/state/sources.lock")
SCOURGE_TEST_SSH_SERVE=0
export SCOURGE_TEST_SSH_SERVE
set +e
OUT=$("$BIN" source check ssh-wifi 2>&1)
code=$?
set -e
[ "$code" = 1 ] || fail "an unreachable ssh source should exit 1, got $code: $OUT"
case "$OUT" in
    *"ssh://"*) ;;
    *) fail "the failure did not name the ssh URL: $OUT" ;;
esac
case "$OUT" in
    *"fetch:"*) ;;
    *) fail "the failure is not a fetch failure: $OUT" ;;
esac
case "$OUT" in
    *"https://"*) fail "an ssh failure fell back to https: $OUT" ;;
esac
[ "$(wc -l < "$SSH_LOG")" -gt "$SSH_LINES" ] ||
    fail "the failure never invoked ssh"
LOCK_AFTER=$(sha256sum "$STATE/state/sources.lock")
[ "$LOCK_BEFORE" = "$LOCK_AFTER" ] || fail "a failed check wrote the lock"
echo "PASS: an unreachable ssh:// source exits 1 with fetch:, no https fallback and nothing written"

echo "== an ssh:// repository's release asset is refused before any transfer"
cat > "$WORK/ssh-asset.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [{
    "id": "ssh-asset",
    "repo": "ssh://git@localhost$WORK/git-bare/wifi.git",
    "channel": "stable",
    "ref": {"kind": "asset", "name": "v1.2.1"},
    "asset": {"name": "wifi-1.2.1.scpkg", "sha256": "$ASSET_SHA"}
  }]
}
EOF
run 0 source add "$WORK/ssh-asset.json"
SSH_LINES=$(wc -l < "$SSH_LOG")
run 1 source check ssh-asset
echo "$OUT" | grep -q 'asset-scheme:' ||
    fail "an ssh:// asset was not refused by scheme: $OUT"
echo "$OUT" | grep -q 'no asset origin is allowlisted' ||
    fail "the refusal did not say an origin is required: $OUT"
case "$OUT" in
    *"git@"*) fail "the refusal echoed the URL userinfo: $OUT" ;;
esac
[ "$(wc -l < "$SSH_LOG")" = "$SSH_LINES" ] ||
    fail "the asset pre-check reached ssh"
echo "PASS: an ssh:// asset with no --asset-origin is refused by scheme, before any transfer"

echo "== --offline never reaches ssh and refuses a network source with no cache"
mkdir -p "$WORK/offline-cache"
SSH_LINES=$(wc -l < "$SSH_LOG")
run 1 source check ssh-wifi --offline --cache "$WORK/offline-cache"
echo "$OUT" | grep -q 'offline:' || fail "offline did not refuse the network source: $OUT"
case "$OUT" in
    *"fetch:"*) fail "offline ran a fetch: $OUT" ;;
esac
[ "$(wc -l < "$SSH_LOG")" = "$SSH_LINES" ] || fail "offline invoked ssh"
echo "PASS: --offline refuses a network source with no cache and never invokes ssh"

echo "PASS: scourge-pkg source add/list/check/switch/reset, CAS, approvals, offline, SSH and refusals"
