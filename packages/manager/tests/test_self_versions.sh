#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# End-to-end test for the manager version tree and the one selector (WS1a).
#
# Usage: sh packages/manager/tests/test_self_versions.sh [scourge-pkg] [scourge-launch]
#
# Offline only: every root is a throwaway under $TMPDIR, driven through
# SCOURGE_ROOT and SCOURGE_FS_ROOT. Nothing here restarts a service, calls
# systemctl or signs anything — those belong to the next WS1a slice.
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

WORK=$(mktemp -d "${TMPDIR:-/tmp}/scourge-self.XXXXXX")
trap 'rm -rf "$WORK"' EXIT INT TERM
export SCOURGE_ROOT="$WORK/rw_data/scourge"
export SCOURGE_FS_ROOT="$WORK"
export SCOURGE_BOOT_ID=test-boot-ws1a
FACTORY="$WORK/app/share/scourge"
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
make_candidate() {
    # make_candidate DIR VERSION BUILD SALT KIND
    python3 - "$1" "$2" "$3" "$4" "$5" "$UNITS" <<'PY'
import hashlib, json, os, sys

path, version, build, salt, kind, units = sys.argv[1:7]
os.makedirs(os.path.join(path, "bin"), exist_ok=True)
os.makedirs(os.path.join(path, "systemd"), exist_ok=True)
os.makedirs(os.path.join(path, "share"), exist_ok=True)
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
if kind == "pkg-only":
    for role in list(bins):
        if role != "scourge-pkg":
            os.remove(os.path.join(path, "bin", role))
            del bins[role]
unit_list = units.split(",")
if kind == "fewer-units":
    unit_list = unit_list[:-1]
for unit in unit_list:
    with open(os.path.join(path, "systemd", unit), "w") as handle:
        handle.write(f"[Unit]\nDescription={unit} {version}\n")
with open(os.path.join(path, "share", "update_gates.json"), "w") as handle:
    handle.write('{"schema":1}\n')
record = {"schema": 1, "version": version, "commit": "dd82aa5",
          "build_id": build, "bins": bins, "units": unit_list,
          "signature": "none" if kind != "bad-signature" else "ed25519:test"}
if kind == "bad-hash":
    record["bins"]["scourged"] = "0" * 64
with open(os.path.join(path, "manager.json"), "w") as handle:
    json.dump(record, handle, indent=2)
PY
}

# A factory tree the image build would write: binaries under /app/share/scourge/bin.
mkdir -p "$FACTORY/bin"
for role in scourged scourge-pkg scourge-term; do
    printf '#!/bin/sh\necho factory-%s\n' "$role" > "$FACTORY/bin/$role"
    chmod 0755 "$FACTORY/bin/$role"
done
[ ! -e "$WORK/etc" ] || fail "the test root must start without a unit directory"

echo "== status before any generation"
run 0 "$BIN" self status
expect "selection=factory"
expect "current=none"
expect "pinned=false"
expect "restart=pending"
run 0 "$LAUNCH" --resolve scourged
[ "$OUT" = "$FACTORY/bin/scourged" ] || fail "factory fallback resolves $OUT"

echo "== a candidate without --approve is refused"
make_candidate "$WORK/cand-a" 0.7.0 build-a one ok
run 18 "$BIN" self install "$WORK/cand-a"
expect "approval-required"
[ ! -e "$SCOURGE_ROOT/state/versions/current" ] || fail "a refused install moved the selector"

echo "== install publishes a hash-pinned generation"
run 0 "$BIN" self install "$WORK/cand-a" --approve
expect "status=installed"
expect "generation=0.7.0+build-a"
expect "previous=none"
expect "restart=pending"
[ -L "$SCOURGE_ROOT/state/versions/current" ] || fail "current is not a symlink"
[ "$(readlink "$SCOURGE_ROOT/state/versions/current")" = "0.7.0+build-a" ] || fail "selector target is wrong"
GEN="$SCOURGE_ROOT/state/versions/0.7.0+build-a"
for role in scourged scourge-pkg scourge-term; do
    [ -x "$GEN/bin/$role" ] || fail "generation is missing bin/$role"
done
[ -f "$GEN/share/update_gates.json" ] || fail "generation is missing share/update_gates.json"
python3 - "$GEN" "$WORK/cand-a" <<'PY'
import hashlib, json, os, sys

gen, cand = sys.argv[1:3]
record = json.load(open(os.path.join(gen, "manager.json")))
assert record["signature"] == "none", record
assert record["version"] == "0.7.0" and record["build_id"] == "build-a", record
for role, pinned in record["bins"].items():
    data = open(os.path.join(gen, "bin", role), "rb").read()
    assert hashlib.sha256(data).hexdigest() == pinned, role
    assert data == open(os.path.join(cand, "bin", role), "rb").read(), role
for unit in record["units"]:
    left = open(os.path.join(gen, "systemd", unit), "rb").read()
    right = open(os.path.join(cand, "systemd", unit), "rb").read()
    assert left == right, unit
PY
run 0 "$LAUNCH" --resolve scourged
[ "$OUT" = "$GEN/bin/scourged" ] || fail "the selector resolves $OUT, not the generation"
for role in scourged scourge-term; do
    run 0 "$LAUNCH" --resolve "$role"
    [ "$OUT" = "$GEN/bin/$role" ] || fail "the selector resolves $OUT for $role"
done
run 0 "$LAUNCH" scourge-term
expect "scourge-term 0.7.0+build-a"
run 0 "$BIN" self status --json
printf '%s' "$OUT" | python3 -c '
import json, sys
status = json.load(sys.stdin)
assert status["selection"] == "generation", status
assert status["current"]["verified"] is True, status
assert status["current"]["id"] == "0.7.0+build-a", status
assert status["current"]["signature"] == "none", status
assert status["factory"]["pinned"] is False, status
'
[ ! -e "$WORK/etc" ] || fail "install wrote a unit outside the generation"

echo "== a candidate that changes units is refused"
make_candidate "$WORK/cand-b" 0.7.0 build-b two fewer-units
run 18 "$BIN" self install "$WORK/cand-b" --approve
expect "units-changed"
[ ! -e "$SCOURGE_ROOT/state/versions/0.7.0+build-b" ] || fail "a refused candidate was published"
[ "$(readlink "$SCOURGE_ROOT/state/versions/current")" = "0.7.0+build-a" ] || fail "selector moved on a refusal"

echo "== a candidate with a wrong pin is refused"
make_candidate "$WORK/cand-c" 0.7.0 build-c three bad-hash
run 18 "$BIN" self install "$WORK/cand-c" --approve
expect "hash-mismatch"

echo "== a candidate that does not pin the roles its units start is refused"
make_candidate "$WORK/cand-pkg" 0.7.0 build-pkg six pkg-only
run 18 "$BIN" self install "$WORK/cand-pkg" --approve
expect "role-not-pinned"
expect "scourged"
[ ! -e "$SCOURGE_ROOT/state/versions/0.7.0+build-pkg" ] || fail "a role-less candidate was published"
[ "$(readlink "$SCOURGE_ROOT/state/versions/current")" = "0.7.0+build-a" ] || fail "selector moved on a refusal"

echo "== a candidate with a signature is refused"
make_candidate "$WORK/cand-d" 0.7.0 build-d four bad-signature
run 18 "$BIN" self install "$WORK/cand-d" --approve
expect "signature-unsupported"

echo "== rollback moves the selector back and forth"
make_candidate "$WORK/cand-b2" 0.7.0 build-b two ok
run 0 "$BIN" self install "$WORK/cand-b2" --approve
expect "generation=0.7.0+build-b"
run 0 "$BIN" self rollback --approve
expect "status=rolled-back"
expect "from=0.7.0+build-b"
expect "to=0.7.0+build-a"
[ "$(readlink "$SCOURGE_ROOT/state/versions/current")" = "0.7.0+build-a" ] || fail "rollback left the wrong selector"
run 0 "$BIN" self rollback --approve
expect "to=0.7.0+build-b"
run 18 "$BIN" self rollback
expect "approval-required"

echo "== a degraded manager still reports and rolls back"
mkdir -p "$SCOURGE_ROOT/state"
printf '{"reason":"test","txn_id":"txn-1","attempts":1,"started_at":0,"boot_id":"test-boot-ws1a"}\n' \
    > "$SCOURGE_ROOT/state/recovery.marker"
run 0 "$BIN" self status
expect "selection=generation"
make_candidate "$WORK/cand-e" 0.7.0 build-e five ok
run 18 "$BIN" self install "$WORK/cand-e" --approve
expect "recovery-required"
[ ! -e "$SCOURGE_ROOT/state/versions/0.7.0+build-e" ] || fail "a refused install published a generation"
run 0 "$BIN" self rollback --approve
expect "to=0.7.0+build-a"
rm -f "$SCOURGE_ROOT/state/recovery.marker"

echo "== a corrupt generation falls back to the factory"
[ "$(readlink "$SCOURGE_ROOT/state/versions/current")" = "0.7.0+build-a" ] || fail "expected build-a to be selected"
printf 'tampered\n' > "$SCOURGE_ROOT/state/versions/0.7.0+build-a/bin/scourged"
run 0 "$LAUNCH" --resolve scourged
[ "$OUT" = "$FACTORY/bin/scourged" ] || fail "a corrupt generation still resolves $OUT"
run 0 "$BIN" self status
expect "selection=factory"
expect "verified=false"

echo "== a selector outside the versions tree is refused"
ln -sfn /etc "$SCOURGE_ROOT/state/versions/current"
run 0 "$BIN" self status
expect "selection=factory"
expect "fallback_reason=current-outside-versions"
run 18 "$BIN" self rollback --approve
expect "current-outside-versions"
run 18 "$BIN" self install "$WORK/cand-a" --approve
expect "current-outside-versions"
run 0 "$LAUNCH" --resolve scourged
[ "$OUT" = "$FACTORY/bin/scourged" ] || fail "an escaped selector still resolves $OUT"

echo "== usage is a stable code"
run 64 "$BIN" self frobnicate
expect "usage"
run 64 "$LAUNCH"
expect "usage"
run 18 "$LAUNCH" scourge-launch
expect "recursion"

echo "== a pinned factory record is verified"
FROOT="$WORK/factory-root"
mkdir -p "$FROOT/app/share/scourge/bin"
mkdir -p "$FROOT/app/share/scourge/scripts" "$FROOT/app/share/scourge/netpolicy" \
    "$FROOT/app/share/scourge/generation/bin"
printf '#!/bin/sh\necho probe\n' > "$FROOT/app/share/scourge/scripts/netpolicy_probe.sh"
printf '[Service]\n' > "$FROOT/app/share/scourge/netpolicy/netpolicy.conf.example"
printf '{"schema":1}\n' > "$FROOT/app/share/scourge/update_gates.json"
printf 'deadbeef  bin/scourged\n' > "$FROOT/app/share/scourge/manifest.sha256"
printf '#!/bin/sh\necho factory-scourged\n' > "$FROOT/app/share/scourge/bin/scourged"
printf '#!/bin/sh\necho factory-term\n' > "$FROOT/app/share/scourge/bin/scourge-term"
printf '#!/bin/sh\necho factory-launcher\n' > "$FROOT/app/share/scourge/bin/scourge-launch"
chmod 0755 "$FROOT/app/share/scourge/bin/scourged" \
    "$FROOT/app/share/scourge/bin/scourge-term" \
    "$FROOT/app/share/scourge/bin/scourge-launch"
python3 - "$FROOT/app/share/scourge" <<'PY'
import hashlib, json, os, sys

root = sys.argv[1]
bins = {}
for role in ("scourged", "scourge-term", "scourge-launch"):
    data = open(os.path.join(root, "bin", role), "rb").read()
    bins[role] = hashlib.sha256(data).hexdigest()
record = {"schema": 1, "version": "0.7.0", "commit": "dd82aa5",
          "build_id": "factory", "bins": bins,
          "units": ["scourged.service", "scourge-recover.service"],
          "signature": "none"}
json.dump(record, open(os.path.join(root, "manager.json"), "w"), indent=2)
PY
run 0 env SCOURGE_ROOT="$FROOT/rw_data/scourge" SCOURGE_FS_ROOT="$FROOT" "$BIN" self status
expect "pinned=true"
for role in scourged scourge-term; do
    run 0 env SCOURGE_ROOT="$FROOT/rw_data/scourge" SCOURGE_FS_ROOT="$FROOT" \
        "$LAUNCH" --resolve "$role"
    [ "$OUT" = "$FROOT/app/share/scourge/bin/$role" ] || fail "the factory resolves $OUT for $role"
done
printf 'tampered\n' > "$FROOT/app/share/scourge/bin/scourged"
run 18 env SCOURGE_ROOT="$FROOT/rw_data/scourge" SCOURGE_FS_ROOT="$FROOT" "$LAUNCH" --resolve scourged
expect "hash-mismatch"

echo "PASS: manager version tree, selector fallback, rollback and refusals"
