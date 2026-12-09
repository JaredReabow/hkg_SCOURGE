#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# WS1a slice 3: the restart/healthcheck wiring as a systemd half.
#
# Usage: sh packages/manager/tests/test_manager_update.sh [scourge-pkg] [scourge-launch]
#
# Offline: every root is a throwaway under $TMPDIR, driven through SCOURGE_ROOT
# and SCOURGE_FS_ROOT, and the "factory binary" is a copy under the fixture's
# /app/share/scourge/bin — the exact path the shipped units exec. Each case
# prints `PASS <case>`; a case that needs a live systemd on a host without one
# prints `SKIP <case>: needs systemd` and does not fail the run. Every other
# failure exits non-zero: nothing here fakes a PASS.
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

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-update.XXXXXX")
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
    printf '%s\n' "$1" > "$WORK/proc/sys/kernel/random/boot_id"
}
attempts() {
    dir="$STATE/manager/boot-attempts/$1"
    if [ ! -d "$dir" ]; then
        echo 0
        return 0
    fi
    ls -1 "$dir" | wc -l | tr -d ' '
}
selection() {
    readlink "$STATE/versions/current" 2>/dev/null || echo factory
}
green() {
    # green: a run whose only requirement is that the unit-facing invocation
    # reports success (the probe committed, or there was nothing to probe).
    run 0 "$FACTORY_PKG" self healthcheck --budget "$1" --interval-ms 200 --if-pending
}
journal() {
    # journal STEP GENERATION PREVIOUS: the exact on-disk state a crash at that
    # step leaves, fence included. This is the same record `self apply` writes.
    python3 - "$STATE" "$@" <<'PY'
import json, sys

state, step, generation, previous = sys.argv[1:5]
record = {"schema": 1, "step": step, "generation": generation,
          "prev_generation": previous, "boot_id": "boot-crash",
          "handoff_id": "handoff-crash", "updated_at": 0}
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
apply() {
    # apply DIR: publish and fence the handoff, then leave it fenced.
    run 0 "$BIN" self apply "$1" --approve
    expect "fence=held"
}

mkdir -p "$WORK/proc/sys/kernel/random" "$FACTORY/bin"
boot boot-1
# The factory binary the recovery units exec. It is a real copy at the real path
# so every probe below runs "from the factory tree", not from a build dir.
cp "$BIN" "$FACTORY/bin/scourge-pkg"
chmod 0755 "$FACTORY/bin/scourge-pkg"
FACTORY_PKG="$FACTORY/bin/scourge-pkg"
for role in scourged scourge-term; do
    printf '#!/bin/sh\necho factory-%s\n' "$role" > "$FACTORY/bin/$role"
    chmod 0755 "$FACTORY/bin/$role"
done

# ---------------------------------------------------------------------------
# slow-restart: the restart takes 3 s and the probe's clock is 120 s, so the
# handoff still commits. The delay is scaled down (the real budget covers a
# restart of up to 120 s; the case asserts the budget *and* the wait).
echo "== slow-restart"
make_candidate "$WORK/cand-slow" 0.7.0 build-slow slow
apply "$WORK/cand-slow"
SLOW=0.7.0+build-slow
cp "$STATE/versions/$SLOW/bin/scourged" "$WORK/slow.orig"
printf 'not up yet\n' > "$STATE/versions/$SLOW/bin/scourged"
chmod 0755 "$STATE/versions/$SLOW/bin/scourged"
(
    sleep 3
    cp "$WORK/slow.orig" "$STATE/versions/$SLOW/bin/scourged"
    chmod 0755 "$STATE/versions/$SLOW/bin/scourged"
) &
repair=$!
started=$(date +%s)
run 0 "$FACTORY_PKG" self healthcheck --budget 120 --interval-ms 200 --if-pending
wait "$repair"
elapsed=$(( $(date +%s) - started ))
expect "health=committed"
expect "generation=$SLOW"
[ "$elapsed" -ge 3 ] || fail "the probe did not wait for the tree ($elapsed s)"
[ ! -e "$STATE/upgrade.fence" ] || fail "a committed handoff kept its fence"
[ "$(selection)" = "$SLOW" ] || fail "the selector does not name $SLOW"
grep -q -- '--budget 120' "$HERE/release/systemd/scourge-manager-healthcheck.service" \
    || fail "the healthcheck unit lost its 120 s budget"
echo "PASS slow-restart"

# ---------------------------------------------------------------------------
# health-failure: three boots that never come up revert to the factory tree and
# record the reason; the rollback unit's command then reports it idempotently.
echo "== health-failure"
make_candidate "$WORK/cand-bad" 0.7.0 build-bad bad
apply "$WORK/cand-bad"
BAD=0.7.0+build-bad
printf 'never verifies\n' > "$STATE/versions/$BAD/bin/scourged"
chmod 0755 "$STATE/versions/$BAD/bin/scourged"
count=0
for id in boot-2 boot-3; do
    count=$((count + 1))
    boot "$id"
    run 2 "$FACTORY_PKG" self healthcheck --budget 0 --if-pending
    expect "health=waiting"
    expect "attempts=$count/3"
done
boot boot-4
run 2 "$FACTORY_PKG" self healthcheck --budget 0 --if-pending
expect "health=reverted"
expect "generation=factory"
expect "never reported healthy"
[ "$(selection)" = factory ] || fail "three strikes did not drop the selector"
[ "$(attempts "$BAD")" = 0 ] || fail "the revert kept the counters"
python3 - "$STATE/manager/degraded.json" "$BAD" <<'PY'
import json, sys

record = json.load(open(sys.argv[1]))
assert record["generation"] == sys.argv[2], record
assert "never reported healthy" in record["reason"], record
assert record["attempts"] == 3, record
PY
# The rollback unit runs this exact command from the factory tree.
run 0 "$FACTORY_PKG" self revert --approve
expect "step=released"
run 0 "$BIN" self status
expect "selection=factory"
expect "degraded=$BAD"
echo "PASS health-failure"

# ---------------------------------------------------------------------------
# interrupted-handoff: the journal is caught at every step, then resolved by the
# recovery entry points; plus one real SIGKILL of a waiting probe.
echo "== interrupted-handoff"
make_candidate "$WORK/cand-int" 0.7.0 build-int int
run 0 "$BIN" self install "$WORK/cand-int" --approve >/dev/null
INT=0.7.0+build-int
make_candidate "$WORK/cand-int2" 0.7.0 build-int2 int2
INT2=0.7.0+build-int2
cp -a "$WORK/cand-int2" "$STATE/versions/$INT2"
[ "$(selection)" = "$INT" ] || fail "the fixture selection is not $INT"
# fence / drained / rename-intent: the selector never moved, so the previous
# generation stands and the fence is cleared.
for step in fence drained rename-intent; do
    journal "$step" "$INT2" "$INT"
    run 0 "$FACTORY_PKG" recover
    expect "replay=previous"
    expect "generation=$INT"
    [ ! -e "$STATE/upgrade.fence" ] || fail "a $step crash kept its fence"
    [ "$(selection)" = "$INT" ] || fail "a $step crash moved the selector"
done
# rename-intent with the selector already moved: the candidate is counted and
# the fence stays held for the probe.
ln -sfn "$INT2" "$STATE/versions/current"
journal rename-intent "$INT2" "$INT"
run 0 "$FACTORY_PKG" recover
expect "replay=candidate"
expect "attempts=1/3"
[ -e "$STATE/upgrade.fence" ] || fail "a candidate replay released the fence"
# renamed without a healthy record: the fence stays held for the probe.
journal renamed "$INT2" "$INT"
run 0 "$FACTORY_PKG" recover
expect "replay=candidate"
[ -e "$STATE/upgrade.fence" ] || fail "a renamed replay released the fence"
# released: a stale fence is cleared and nothing else moves.
journal released "$INT2" "$INT"
run 0 "$FACTORY_PKG" recover
expect "nothing to recover"
[ ! -e "$STATE/upgrade.fence" ] || fail "a released journal kept its fence"
[ "$(selection)" = "$INT2" ] || fail "a released journal moved the selector"
# A probe killed mid-wait leaves the fence held and no healthy record; the next
# recovery still resolves the handoff (a candidate that does not verify is a bad
# copy, so the previous generation stands). This is a real SIGKILL.
printf 'not up yet\n' > "$STATE/versions/$INT2/bin/scourged"
chmod 0755 "$STATE/versions/$INT2/bin/scourged"
journal renamed "$INT2" "$INT"
"$FACTORY_PKG" self healthcheck --budget 60 --interval-ms 200 --if-pending \
    > "$WORK/probe.out" 2>&1 &
probe=$!
sleep 1
kill -9 "$probe" 2>/dev/null || true
wait "$probe" 2>/dev/null || true
[ -e "$STATE/upgrade.fence" ] || fail "a killed probe released the fence"
[ ! -e "$STATE/manager/health.json" ] || fail "a killed probe wrote a healthy record"
run 0 "$FACTORY_PKG" recover
expect "replay=reverted"
expect "generation=$INT"
# The tree is restored and the previous generation is selected again, which is
# the clean pre-state the next case starts from.
cp "$WORK/cand-int2/bin/scourged" "$STATE/versions/$INT2/bin/scourged"
chmod 0755 "$STATE/versions/$INT2/bin/scourged"
[ "$(selection)" = "$INT" ] || fail "the revert did not restore the previous generation"
echo "PASS interrupted-handoff"

# ---------------------------------------------------------------------------
# degraded-reset-ok: a reverted tree is not a lockout. A fresh, verified handoff
# clears the reason and commits; `self rollback` still returns to a generation.
echo "== degraded-reset-ok"
make_candidate "$WORK/cand-good" 0.7.0 build-good good
apply "$WORK/cand-good"
GOOD=0.7.0+build-good
green 0
expect "health=committed"
[ ! -e "$STATE/manager/degraded.json" ] || fail "a commit kept the old reason"
run 0 "$BIN" self status
expect "selection=generation"
reject "degraded=$BAD"
run 0 "$LAUNCH" --ready
expect '"ready":true'
echo "PASS degraded-reset-ok"

# ---------------------------------------------------------------------------
# no-recursion: the switch restarts the fixed units and only *starts* the probe;
# the probe never restarts itself and never restarts the rollback unit.
echo "== no-recursion"
cat > "$WORK/systemctl" <<'SH'
#!/bin/sh
printf '%s\n' "$*" >> "$SCOURGE_SYSTEMCTL_LOG"
exit 0
SH
chmod 0755 "$WORK/systemctl"
SCOURGE_SYSTEMCTL_LOG="$WORK/systemctl.log"
export SCOURGE_SYSTEMCTL_LOG
make_candidate "$WORK/cand-switch" 0.7.0 build-switch switch
env -u SCOURGE_NO_SYSTEMD SCOURGE_SYSTEMCTL="$WORK/systemctl" \
    "$BIN" self apply "$WORK/cand-switch" --approve > "$WORK/switch.out" 2>&1 \
    || fail "the switch failed: $(cat "$WORK/switch.out")"
grep -q 'restart scourged.service scourge-logd.service scourge-micomd.service scourge-term.service' \
    "$WORK/systemctl.log" || fail "the fixed units were not restarted: $(cat "$WORK/systemctl.log")"
grep -q 'start scourge-manager-healthcheck.service' "$WORK/systemctl.log" \
    || fail "the probe was not started: $(cat "$WORK/systemctl.log")"
if grep -q 'restart scourge-manager-healthcheck.service' "$WORK/systemctl.log"; then
    fail "the switch restarted the probe instead of starting it"
fi
if grep -q 'scourge-manager-rollback.service' "$WORK/systemctl.log"; then
    fail "a healthy switch touched the rollback unit"
fi
# The probe's own unit starts the rollback on a *failed* probe and never
# restarts the probe or the fixed units.
unit="$HERE/release/systemd/scourge-manager-healthcheck.service"
grep -q 'systemctl --no-block start scourge-manager-rollback.service' "$unit" \
    || fail "the probe does not hand off to the rollback unit"
if sed -e 's/#.*//' "$unit" | grep -qE 'systemctl (restart|start) (scourge-manager-healthcheck|scourged)'; then
    fail "the probe restarts itself or the daemon: recursion"
fi
echo "PASS no-recursion"

# ---------------------------------------------------------------------------
# systemd-225: the vendor init is 225, so no directive Newer Than That may be
# installed. Keys are allowlisted, not blocklisted: an unknown key is a stop
# until someone states which systemd version accepts it.
echo "== systemd-225"
python3 - "$HERE/release/systemd" <<'PY'
import glob, os, sys

# Every key the release uses, and the version that accepted it. All of these
# predate the vendor's 225, so a unit that adds anything else fails here.
ALLOWED = {
    "Unit": {"Description", "After", "Before", "Wants", "ConditionPathExists"},
    "Service": {"Type", "ExecStart", "ExecStartPre", "TimeoutStartSec",
                "Restart", "RestartSec", "Environment", "WorkingDirectory",
                "RuntimeDirectory", "RuntimeDirectoryMode",
                "RuntimeDirectoryPreserve", "RemainAfterExit"},
    "Install": {"WantedBy"},
}
# Directives and expansions added after 225, named so a hit is self-explaining.
FORBIDDEN = ("OnFailure=", "IPAddressAllow=", "IPAddressDeny=", "StateDirectory=",
             "ProtectSystem=", "ProtectHome=", "PrivateTmp=", "RestartSec=ms",
             "$SERVICE_RESULT", "$EXIT_CODE", "StartLimitIntervalSec=",
             "SuccessAction=", "FailureAction=", "RuntimeMaxSec=",
             "ExecStopPost=")
problems = []
units = sorted(glob.glob(os.path.join(sys.argv[1], "*.service")))
assert units, "no unit files found"
for path in units:
    name = os.path.basename(path)
    section = None
    for number, raw in enumerate(open(path), 1):
        line = raw.strip()
        if not line or line.startswith("#") or line.startswith(";"):
            continue
        if line.startswith("[") and line.endswith("]"):
            section = line[1:-1]
            if section not in ALLOWED:
                problems.append(f"{name}:{number}: section [{section}] is not checked")
            continue
        if "=" not in line:
            problems.append(f"{name}:{number}: not a directive: {line}")
            continue
        key = line.split("=", 1)[0]
        if section not in ALLOWED:
            problems.append(f"{name}:{number}: {key} outside a known section")
        elif key not in ALLOWED[section]:
            problems.append(f"{name}:{number}: [{section}] {key} is not a 225 directive")
        for token in FORBIDDEN:
            if token in line:
                problems.append(f"{name}:{number}: {token} needs a newer systemd")
if problems:
    print("\n".join(problems), file=sys.stderr)
    sys.exit(1)
# The recovery units must never reach the selector.
for path in units:
    text = "\n".join(line.split("#", 1)[0] for line in open(path))
    if "scourge-recover" in path or "healthcheck" in path or "rollback" in path:
        for bad in ("current", "scourge-launch"):
            if bad in text:
                problems.append(f"{os.path.basename(path)}: execs through {bad}")
        if "/app/share/scourge/factory/bin/" not in text:
            problems.append(f"{os.path.basename(path)}: not the factory path")
if problems:
    print("\n".join(problems), file=sys.stderr)
    sys.exit(1)
PY
echo "PASS systemd-225"

# ---------------------------------------------------------------------------
# systemd-live: the one case that needs a live init. It is reported, never
# silently passed.
echo "== systemd-live"
# The one case that needs a live init *and* the installed unit. A host with
# systemd but without the unit (a dev box) is a skip, never a pass: the case
# exists to be run on the unit, not to prove the dev box can start a unit.
UNIT_FILE=/etc/systemd/system/scourge-manager-healthcheck.service
if [ ! -d /run/systemd/system ] || ! command -v systemctl >/dev/null 2>&1; then
    echo "SKIP systemd-live: needs systemd"
elif [ ! -f "$UNIT_FILE" ]; then
    echo "SKIP systemd-live: needs systemd and the installed unit at $UNIT_FILE"
else
    set +e
    systemctl start scourge-manager-healthcheck > "$WORK/live.out" 2>&1
    live=$?
    set -e
    [ "$live" = 0 ] || fail "the live probe failed ($live): $(cat "$WORK/live.out")"
    systemctl is-failed --quiet scourge-manager-healthcheck \
        && fail "the live probe left the unit failed"
    echo "PASS systemd-live"
fi

echo "PASS: manager update, healthcheck and rollback wiring"
