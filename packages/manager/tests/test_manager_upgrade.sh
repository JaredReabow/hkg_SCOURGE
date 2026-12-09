#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end test for the upgrade fence, the journal, boot accounting and the
# healthcheck (WS1a, second slice).
#
# Usage: sh packages/manager/tests/test_manager_upgrade.sh [scourge-pkg] [scourge-launch]
#
# Offline only: every root is a throwaway under $TMPDIR, driven through
# SCOURGE_ROOT and SCOURGE_FS_ROOT. Nothing here starts a service: the switch
# runs with SCOURGE_NO_SYSTEMD=1, so `restart=skipped` is the expected result.
# A "boot" is a new boot id file under the fixture root, because the boot id is
# the attempt token.
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
BIN=${1:-"$ROOT/third_party/rust/build/manager-host/debug/scourge-pkg"}
LAUNCH=${2:-"$ROOT/third_party/rust/build/manager-host/debug/scourge-launch"}
for tool in "$BIN" "$LAUNCH"; do
    [ -x "$tool" ] || {
        echo "ERROR: manager binary not found at $tool" >&2
        echo "  Run: cd packages/manager && sh scripts/test.sh   (or cargo build --bins)" >&2
        exit 1
    }
done
command -v python3 >/dev/null 2>&1 || { echo "ERROR: python3 is required" >&2; exit 1; }

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-upgrade.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
export SCOURGE_ROOT="$WORK/rw_data/scourge"
export SCOURGE_FS_ROOT="$WORK"
export SCOURGE_NO_SYSTEMD=1
unset SCOURGE_BOOT_ID || true
FACTORY="$WORK/app/share/scourge"
STATE="$SCOURGE_ROOT/state"
UNITS="scourged.service,scourge-logd.service,scourge-manager-healthcheck.service,scourge-manager-rollback.service,scourge-micomd.service,scourge-recover.service,scourge-term.service"

fail() {
    echo "FAIL: $*" >&2
    exit 1
}
run() {
    # run <expected-exit> <binary> <args...>; captures stdout+stderr in $OUT
    expected=$1
    binary=$2
    shift 2
    set +e
    OUT=$("$binary" "$@" 2>&1)
    code=$?
    set -e
    [ "$code" = "$expected" ] || fail "$binary $* exited $code (want $expected): $OUT"
}
expect() {
    printf '%s\n' "$OUT" | grep -qF -- "$1" || fail "missing '$1' in: $OUT"
}
reject() {
    if printf '%s\n' "$OUT" | grep -qF -- "$1"; then
        fail "unexpected '$1' in: $OUT"
    fi
}
boot() {
    # boot <id>: the boot id is the attempt token, so this is the next boot.
    printf '%s\n' "$1" > "$WORK/proc/sys/kernel/random/boot_id"
}
attempts() {
    # attempts <generation>: how many boots that generation has spent.
    dir="$STATE/manager/boot-attempts/$1"
    if [ ! -d "$dir" ]; then
        echo 0
        return 0
    fi
    ls -1 "$dir" | wc -l | tr -d ' '
}
journal() {
    # journal STEP GENERATION PREVIOUS HANDOFF: the exact on-disk state a crash
    # at that step leaves, fence included.
    python3 - "$STATE" "$@" <<'PY'
import json, sys

state, step, generation, previous, handoff = sys.argv[1:6]
record = {"schema": 1, "step": step, "generation": generation,
          "prev_generation": previous, "boot_id": "boot-7",
          "handoff_id": handoff, "updated_at": 0}
json.dump(record, open(state + "/manager/journal.json", "w"), indent=2)
fence = dict(record)
fence["opened_at"] = 0
json.dump(fence, open(state + "/upgrade.fence", "w"), indent=2)
PY
}
make_candidate() {
    # make_candidate DIR VERSION BUILD SALT
    python3 - "$1" "$2" "$3" "$4" "$UNITS" <<'PY'
import hashlib, json, os, sys

path, version, build, salt, units = sys.argv[1:6]
for sub in ("bin", "systemd", "share"):
    os.makedirs(os.path.join(path, sub), exist_ok=True)
roles = ["scourged", "scourge-pkg", "scourge-logd", "scourge-micomd",
         "scourge-recover", "scourge-term"]
bins = {}
for role in roles:
    data = f"#!/bin/sh\necho {role} {version}+{build} {salt}\n".encode()
    target = os.path.join(path, "bin", role)
    with open(target, "wb") as handle:
        handle.write(data)
    os.chmod(target, 0o755)
    bins[role] = hashlib.sha256(data).hexdigest()
unit_list = units.split(",")
for unit in unit_list:
    with open(os.path.join(path, "systemd", unit), "w") as handle:
        handle.write(f"[Unit]\nDescription={unit} {version}\n")
record = {"schema": 1, "version": version, "commit": "dd82aa5",
          "build_id": build, "bins": bins, "units": unit_list,
          "signature": "none"}
with open(os.path.join(path, "manager.json"), "w") as handle:
    json.dump(record, handle, indent=2)
PY
}

mkdir -p "$WORK/proc/sys/kernel/random" "$FACTORY/bin"
boot boot-1
for role in scourged scourge-pkg scourge-term; do
    printf '#!/bin/sh\necho factory-%s\n' "$role" > "$FACTORY/bin/$role"
    chmod 0755 "$FACTORY/bin/$role"
done

echo "== status starts clean"
run 0 "$BIN" self status
expect "selection=factory"
expect "fence=false"
reject "journal_step="
run 0 "$LAUNCH" --ready
expect '"ready":true'
expect '"generation":"factory"'
expect '"step":"none"'

echo "== an apply without --approve is refused and leaves no fence"
make_candidate "$WORK/cand-a" 0.7.0 build-a one
run 18 "$BIN" self apply "$WORK/cand-a"
expect "approval-required"
[ ! -e "$STATE/upgrade.fence" ] || fail "a refused apply wrote a fence"
[ ! -e "$STATE/versions/0.7.0+build-a" ] || fail "a refused apply published a tree"

echo "== apply fences, journals every step and skips the restart"
run 0 "$BIN" self apply "$WORK/cand-a" --approve
expect "status=applied"
expect "generation=0.7.0+build-a"
expect "previous=factory"
expect "fence=held"
expect "restart=skipped"
expect "attempt_limit=3"
[ -f "$STATE/upgrade.fence" ] || fail "apply did not write the fence"
[ "$(readlink "$STATE/versions/current")" = "0.7.0+build-a" ] || fail "the selector did not move"
python3 - "$STATE/manager/journal.json" <<'PY'
import json, sys

journal = json.load(open(sys.argv[1]))
assert journal["step"] == "renamed", journal
assert journal["generation"] == "0.7.0+build-a", journal
assert journal["prev_generation"] == "", journal
assert journal["boot_id"] == "boot-1", journal
assert journal["handoff_id"], journal
PY
run 0 "$BIN" self status
expect "fence=true"
expect "journal_step=renamed"
expect "journal_generation=0.7.0+build-a"
run 0 "$LAUNCH" --ready
expect '"ready":true'
expect '"generation":"0.7.0+build-a"'
expect '"step":"renamed"'

echo "== a fenced manager refuses mutators and still recovers"
make_candidate "$WORK/cand-b" 0.7.0 build-b two
run 18 "$BIN" self install "$WORK/cand-b" --approve
expect "upgrade-fenced"
expect "repair: scourge-pkg recover"
[ ! -e "$STATE/versions/0.7.0+build-b" ] || fail "a fenced install published a tree"
run 0 "$BIN" self status
expect "fence=true"

echo "== the healthcheck commits the handoff and releases the fence"
run 0 "$BIN" self healthcheck
expect "health=committed"
expect "generation=0.7.0+build-a"
expect "step=released"
[ ! -e "$STATE/upgrade.fence" ] || fail "a committed handoff kept its fence"
python3 - "$STATE/manager/health.json" <<'PY'
import json, sys

record = json.load(open(sys.argv[1]))
assert record["generation"] == "0.7.0+build-a", record
assert record["verdict"] == "healthy", record
assert record["handoff_id"], record
PY
run 0 "$LAUNCH" --ready
expect '"ready":true'
expect '"step":"released"'
run 0 "$BIN" self status
expect "fence=false"

echo "== a boot attempt counts once per boot id, not once per role"
run 0 "$LAUNCH" scourge-term
expect "scourge-term 0.7.0+build-a"
run 0 "$LAUNCH" scourge-term
[ "$(attempts 0.7.0+build-a)" = "1" ] || fail "one boot spent $(attempts 0.7.0+build-a) attempts"
[ -f "$STATE/manager/boot-attempts/0.7.0+build-a/boot-1" ] || fail "the attempt marker is not named by boot id"
boot boot-2
run 0 "$LAUNCH" scourge-term
[ "$(attempts 0.7.0+build-a)" = "2" ] || fail "a second boot did not spend a second attempt"
run 0 "$LAUNCH" --resolve scourge-term
expect "scourge-term"
[ "$(attempts 0.7.0+build-a)" = "2" ] || fail "--resolve must not spend an attempt"

echo "== a healthy handoff clears that generation's attempts"
boot boot-3
run 0 "$BIN" self apply "$WORK/cand-b" --approve
expect "previous=0.7.0+build-a"
run 0 "$LAUNCH" scourge-term
[ "$(attempts 0.7.0+build-b)" = "1" ] || fail "the boot did not count for the candidate"
run 0 "$BIN" self healthcheck
expect "health=committed"
expect "generation=0.7.0+build-b"
[ "$(attempts 0.7.0+build-b)" = "0" ] || fail "a healthy record kept its attempts"
[ "$(attempts 0.7.0+build-a)" = "2" ] || fail "a healthy handoff cleared another generation's attempts"

echo "== a candidate deleted after the rename replays to the previous generation"
make_candidate "$WORK/cand-c" 0.7.0 build-c three
run 0 "$BIN" self apply "$WORK/cand-c" --approve
expect "previous=0.7.0+build-b"
[ -f "$STATE/upgrade.fence" ] || fail "apply did not fence the handoff"
rm -rf "$STATE/versions/0.7.0+build-c"
run 0 "$BIN" recover
expect "replay=reverted"
expect "generation=0.7.0+build-b"
expect "does not verify"
[ "$(readlink "$STATE/versions/current")" = "0.7.0+build-b" ] || fail "the previous generation was not restored"
[ ! -e "$STATE/upgrade.fence" ] || fail "the revert kept the fence"
python3 - "$STATE/manager/degraded.json" <<'PY'
import json, sys

degraded = json.load(open(sys.argv[1]))
assert degraded["generation"] == "0.7.0+build-c", degraded
assert "does not verify" in degraded["reason"], degraded
PY

echo "== a revert never wedges the next handoff (DS1017)"
make_candidate "$WORK/cand-c2" 0.7.0 build-c2 six
run 0 "$BIN" self apply "$WORK/cand-c2" --approve
expect "status=applied"
expect "previous=0.7.0+build-b"
[ ! -e "$STATE/manager/degraded.json" ] || fail "a new handoff kept the old reason"
run 0 "$LAUNCH" --ready
expect '"ready":true'
run 0 "$BIN" self healthcheck
expect "health=committed"
expect "generation=0.7.0+build-c2"
[ ! -e "$STATE/manager/degraded.json" ] || fail "a commit kept the old reason"
for later in a1 a2 a3; do
    boot "boot-$later"
    run 0 "$LAUNCH" scourge-term
    run 0 "$BIN" recover
done
[ "$(readlink "$STATE/versions/current")" = "0.7.0+build-c2" ] || fail "a committed generation was reverted later"
run 0 "$LAUNCH" --ready
expect '"ready":true'

echo "== three failed boots revert that generation to the factory tree"
make_candidate "$WORK/cand-d" 0.7.0 build-d four
run 0 "$BIN" self apply "$WORK/cand-d" --approve
expect "previous=0.7.0+build-c2"
[ "$(attempts 0.7.0+build-d)" = "0" ] || fail "apply must not pre-spend an attempt"
for attempt in 4 5 6; do
    boot "boot-$attempt"
    run 0 "$LAUNCH" scourge-term
    run 0 "$BIN" recover
done
expect "replay=reverted"
expect "generation=factory"
expect "reason="
expect "never reported healthy"
[ ! -e "$STATE/versions/current" ] || fail "a reverted handoff kept a selector"
[ "$(attempts 0.7.0+build-d)" = "0" ] || fail "reverting kept the counters"
[ -f "$STATE/manager/boot-attempts/0.7.0+build-a/boot-1" ] || fail "another generation's counter was touched"
python3 - "$STATE/manager/degraded.json" <<'PY'
import json, sys

degraded = json.load(open(sys.argv[1]))
assert degraded["generation"] == "0.7.0+build-d", degraded
assert "never reported healthy" in degraded["reason"], degraded
assert degraded["attempts"] == 3, degraded
PY
run 0 "$BIN" self status
expect "selection=factory"
expect "degraded=0.7.0+build-d"
expect "degraded_reason="
run 2 "$LAUNCH" --ready
expect '"ready":false'

echo "== a healthcheck that names another generation never commits"
# The owner has read the revert reason and cleared it (the repair step this
# slice exposes through `self status`; a reset/repair command lands later).
rm -f "$STATE/manager/degraded.json"
journal renamed 0.7.0+build-d 0.7.0+build-b handoff-mismatch-1
run 2 "$BIN" self healthcheck
expect "health=waiting"
expect "reason="
expect "the selector names factory"
[ -f "$STATE/upgrade.fence" ] || fail "a mismatched healthcheck released the fence"
[ ! -e "$STATE/manager/health.json" ] || fail "a mismatched healthcheck wrote a healthy record"
run 0 "$BIN" self status
expect "fence=true"

echo "== a fence before the rename replays to the previous generation"
journal fence 0.7.0+build-e 0.7.0+build-a handoff-crash-1
run 0 "$BIN" recover
expect "replay=previous"
expect "generation=factory"
expect "step=fence"
[ ! -e "$STATE/upgrade.fence" ] || fail "a fence-only crash kept its fence"
[ ! -e "$STATE/versions/current" ] || fail "the selector moved on a fence-only crash"

echo "== the recovery JSON names the replay it performed"
journal renamed 0.7.0+build-d 0.7.0+build-b handoff-crash-2
run 0 "$BIN" recover --json
printf '%s' "$OUT" | python3 -c 'import json, sys
document = json.load(sys.stdin)
assert document["replay"]["state"] == "candidate", document
assert document["replay"]["step"] == "renamed", document
assert document["replay"]["attempt"], document
'

echo "PASS: upgrade fence, journal replay, boot attempts and healthcheck"
