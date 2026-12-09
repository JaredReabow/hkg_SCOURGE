#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

# Mode V preparation for package-manager-lifecycle.
#
# WIP - harness scaffold, not VM-validated. This prep runs in the research
# shell before the systemd handoff. It mounts the payload stick, refuses to
# continue without the manager guest fixture and the synthetic test bundle,
# installs /opt/scourge/tests/package-lifecycle.sh plus
# scourge-package-test.service, enables the unit with a multi-user.target.wants
# link, and prints P28_PREP_OK. Every refusal prints one
# ``P30_PREP_FAIL <reason>`` line and exits 1, so a missing fixture fails the
# scenario closed instead of looking like a boot-only pass. Nothing here reads
# or writes OEM material.
#
# Payload layout (all synthetic, supplied by the P4.3/P1.11 lane):
#   scourge-tests/bundle/manifest.json  schema-2 directory bundle, unsigned
#   scourge-tests/gates.json            synthetic manager gate table
#   scourge-tests/pre-image             original bytes of the restored fixture
#
# Manager guest fixture contract (P1.11):
#   $SCOURGE_GUEST_MANAGER_DIR/bin/scourge-pkg   (default /opt/scourge/manager)
# The scenario is not a release gate until that binary and an image carrying it
# exist; P5.2 owns the lifecycle assertions.
set -u
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/app/bin

STICK=/media/package
MANAGER_DIR=${SCOURGE_GUEST_MANAGER_DIR:-/opt/scourge/manager}
MANAGER=$MANAGER_DIR/bin/scourge-pkg
TESTS=/opt/scourge/tests
FIXTURE=/opt/scourge/tests/fixture.txt
UNIT=scourge-package-test.service
WANTS=/etc/systemd/system/multi-user.target.wants

fail() {
    echo "P30_PREP_FAIL $1"
    exit 1
}

mount_stick() {
    mkdir -p "$STICK"
    modprobe ehci-pci 2>/dev/null || true
    modprobe usb-storage 2>/dev/null || true
    modprobe sd_mod 2>/dev/null || true
    sleep 3
    for attempt in 1 2 3 4 5 6 7 8 9 10; do
        for dev in /dev/sd?; do
            [ -b "$dev" ] || continue
            mount -o ro "$dev" "$STICK" 2>/dev/null || continue
            if [ -f "$STICK/scourge-tests/bundle/manifest.json" ]; then
                return 0
            fi
            umount "$STICK" 2>/dev/null || true
        done
        sleep 1
    done
    return 1
}

mount_stick || fail payload-stick-missing
[ -f "$STICK/scourge-tests/gates.json" ] || fail package-test-gates-missing
[ -f "$STICK/scourge-tests/pre-image" ] || fail package-test-pre-image-missing
[ -x "$MANAGER" ] || fail "manager-guest-fixture-missing path=$MANAGER"

mkdir -p "$TESTS" "$TESTS/bundle" "$WANTS" || fail tests-directory
cp -R "$STICK/scourge-tests/bundle/." "$TESTS/bundle/" || fail bundle-copy
cp "$STICK/scourge-tests/gates.json" "$TESTS/gates.json" || fail gates-copy
cp "$STICK/scourge-tests/pre-image" "$FIXTURE" || fail pre-image-copy
chmod 0644 "$FIXTURE" || fail pre-image-mode
sha256sum "$FIXTURE" | cut -d' ' -f1 >"$TESTS/pre.sha256" || fail pre-image-hash
stat -c %a "$FIXTURE" >"$TESTS/pre.mode" || fail pre-image-mode-read

# The projection's /rw_data is a separate partition (p11). A direct systemd
# handoff does not run esinit's fstab selection, so mount it here; when the
# mount is unavailable the manager state lives on the p5 root and the log says
# so instead of silently pretending the partition was used.
mkdir -p /rw_data
if grep -qs ' /rw_data ' /proc/mounts; then
    :
elif mount -t ext4 /dev/mmcblk0p11 /rw_data 2>/dev/null; then
    echo 'P30_NOTE rw_data=p11'
else
    echo 'P30_NOTE rw_data=rootfs-fallback'
fi

cat >"$TESTS/package-lifecycle.sh" <<'RUNNER'
#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# WIP - harness scaffold for the Mode V package lifecycle. Executed by
# scourge-package-test.service as root after the systemd handoff. It drives the
# real manager CLI and prints one HARNESS_CHECK line per step on the console so
# the serial evidence maps to the scenario checks. Any failed step prints the
# remaining checks as FAIL and powers the guest off; it never reports a pass it
# did not observe. Every warning ID is read from `plan --json`; none is
# hard-coded. P5.2 owns the final assertions and flag alignment.
set -u
export PATH=/opt/scourge/manager/bin:/bin:/sbin:/usr/bin:/usr/sbin
export SCOURGE_ROOT=/rw_data/scourge
export SCOURGE_FS_ROOT=/
export SCOURGE_GATES=/opt/scourge/tests/gates.json
export SCOURGE_NO_REMOUNT=1

TESTS=/opt/scourge/tests
BUNDLE=$TESTS/bundle
FIXTURE=$TESTS/fixture.txt
MANAGER=/opt/scourge/manager/bin/scourge-pkg
RECEIPT=$SCOURGE_ROOT/state/receipts/last.json
ID=
TRUST=
REMAINING="pm-plan pm-install pm-receipt pm-reboot pm-remove pm-restore pm-recover"

# Hard plan warnings are platform-classified and each one needs its own
# --accept-warning value: the stable code when the warning carries one, else
# the generated warning ID. The manager has no
# accept-all. `plan --json` prints pretty JSON (one field per line), so this
# walks the `warnings` array by brace depth and prints `<value> <h1>` for every
# Hard warning. Depth tracking keeps a `[` or `{` inside a warning body from
# being read as structure, and Soft warnings are skipped because they have no
# accept control.
PLAN_WARNINGS_AWK='
BEGIN { active = 0; depth = 0; id = ""; code = ""; spec = ""; h1 = 0 }
!active && /^[[:space:]]*"warnings"[[:space:]]*:[[:space:]]*\[[[:space:]]*\]/ { exit }
!active && /^[[:space:]]*"warnings"[[:space:]]*:[[:space:]]*\[[[:space:]]*$/ { active = 1; next }
!active { next }
depth == 0 && /^[[:space:]]*\][[:space:]]*,?[[:space:]]*$/ { exit }
/^[[:space:]]*\{[[:space:]]*$/ { depth++; id = ""; code = ""; spec = ""; h1 = 0; next }
/^[[:space:]]*\},?[[:space:]]*$/ {
    if (depth == 1 && spec == "hard" && id != "") printf "%s %d\n", (code != "" ? code : id), h1
    if (depth > 0) depth--
    next
}
depth == 1 && /^[[:space:]]*"code"[[:space:]]*:/ { split($0, f, "\""); code = f[4]; next }
depth == 1 && /^[[:space:]]*"id"[[:space:]]*:/ { split($0, f, "\""); id = f[4]; next }
depth == 1 && /^[[:space:]]*"severity"[[:space:]]*:/ { split($0, f, "\""); spec = f[4]; next }
depth == 1 && /^[[:space:]]*"h1"[[:space:]]*:/ { h1 = ($0 ~ /true/) ? 1 : 0; next }
'

exec >/dev/console 2>&1

mark() {
    echo "HARNESS_CHECK $1 PASS"
    REMAINING=$(echo " $REMAINING " | sed "s/ $1 / /")
}

finish() {
    sync
    echo P31_RUNNER_DONE
    systemctl poweroff -f 2>/dev/null || poweroff -f 2>/dev/null || true
    exit 0
}

abort() {
    echo "HARNESS_FAIL $1 ($2)"
    for check in $REMAINING; do
        echo "HARNESS_CHECK $check FAIL"
    done
    finish
}

[ -x "$MANAGER" ] || abort pm-plan manager-cli-missing
[ -f "$BUNDLE/manifest.json" ] || abort pm-plan bundle-manifest-missing

ID=$(sed -n 's/^[[:space:]]*"id"[[:space:]]*:[[:space:]]*"\([^"]\{1,64\}\)".*/\1/p' \
    "$BUNDLE/manifest.json" | head -1)
[ -n "$ID" ] || abort pm-plan package-id-unreadable

# pm-plan: a dry-run plan with a consent fingerprint and the platform's warning
# set. `plan` writes nothing; its Hard warning IDs are what `apply` must accept
# one at a time.
"$MANAGER" plan "$BUNDLE" --allow-unsigned --json \
    >/tmp/pm-plan.json 2>/tmp/pm-plan.err \
    || abort pm-plan "plan failed rc=$?"
grep -q '^[[:space:]]*"plan_id"[[:space:]]*:' /tmp/pm-plan.json \
    || abort pm-plan plan-id-missing
awk "$PLAN_WARNINGS_AWK" /tmp/pm-plan.json >/tmp/pm-warnings.txt \
    || abort pm-plan plan-warnings-parse-failed
[ -s /tmp/pm-warnings.txt ] || abort pm-plan plan-hard-warnings-missing

WARN_ARGS=
H1_ARG=
while read -r warning_value warning_h1; do
    case "$warning_value" in
        warn-?*|*.*) ;;
        *) abort pm-plan "plan-warning-value-unexpected:$warning_value" ;;
    esac
    WARN_ARGS="$WARN_ARGS --accept-warning $warning_value"
    [ "$warning_h1" = 1 ] && H1_ARG=--confirm-h1
done </tmp/pm-warnings.txt
mark pm-plan

# pm-install: apply under the plan's own consent fingerprint (the default) with
# every Hard warning ID accepted separately, plus the typed H1 confirmation when
# the plan carries one.
"$MANAGER" apply "$BUNDLE" --approve --allow-unsigned \
    $WARN_ARGS $H1_ARG --json >/tmp/pm-apply.json 2>/tmp/pm-apply.err \
    || abort pm-install "apply failed rc=$?"
grep -q '^[[:space:]]*"status"[[:space:]]*:' /tmp/pm-apply.json \
    || abort pm-install apply-receipt-missing
mark pm-install

# pm-receipt: a fresh process reads the installed state and the durable receipt.
# The receipt records the trust decision the apply ran under and the accepted
# warning IDs; the trust decision also governs the remove step below.
"$MANAGER" status "$ID" --json >/tmp/pm-status.json 2>/tmp/pm-status.err \
    || abort pm-receipt "status failed rc=$?"
grep -q '^[[:space:]]*"installed"[[:space:]]*:' /tmp/pm-status.json \
    || abort pm-receipt status-installed-missing
[ -f "$RECEIPT" ] || abort pm-receipt receipt-file-missing
grep -q '"action"[[:space:]]*:[[:space:]]*"apply"' "$RECEIPT" \
    || abort pm-receipt receipt-action-not-apply
grep -q "\"package\"[[:space:]]*:[[:space:]]*\"$ID\"" "$RECEIPT" \
    || abort pm-receipt receipt-package-mismatch
TRUST=$(sed -n 's/^[[:space:]]*"trust"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    "$RECEIPT" | head -1)
[ -n "$TRUST" ] || abort pm-receipt receipt-trust-missing
echo "P31_NOTE receipt-trust=$TRUST"
mark pm-receipt

# pm-reboot: cold-state re-read only. A real reboot of the same disk is the
# P5.2 gate; this proves the installed state is on disk, not process memory.
echo 'P31_NOTE pm-reboot cold-state-only'
if "$MANAGER" list --json >/tmp/pm-list.json 2>&1 \
        && grep -q "\"$ID\"" /tmp/pm-list.json; then
    mark pm-reboot
else
    abort pm-reboot "cold-state list lost the package"
fi

# pm-remove: the current remove contract is `remove <id> --approve`, and it needs
# the install receipt pm-receipt just checked. There is no remove dry-run and no
# consent fingerprint on this command yet: the H1, consent fingerprint and typed
# confirmation for remove arrive with P1.16 and must be wired here then - do not
# invent flags for them now. --allow-unsigned repeats the receipt's trust
# decision; the current remove accepts but does not yet consume it.
REMOVE_ARGS=
case "$TRUST" in
    unsigned) REMOVE_ARGS=--allow-unsigned ;;
    signed:*|manager|unknown) ;;
    *) abort pm-remove "remove-trust-unknown:$TRUST" ;;
esac
"$MANAGER" remove "$ID" --approve $REMOVE_ARGS \
    >/tmp/pm-remove.json 2>/tmp/pm-remove.err \
    || abort pm-remove "remove failed rc=$?"
grep -q '^[[:space:]]*"status"[[:space:]]*:' /tmp/pm-remove.json \
    || abort pm-remove remove-receipt-missing
mark pm-remove

# pm-restore: the prior file is back byte-for-byte with its original mode.
WANT=$(cat "$TESTS/pre.sha256" 2>/dev/null)
MODE=$(cat "$TESTS/pre.mode" 2>/dev/null)
GOT=$(sha256sum "$FIXTURE" 2>/dev/null | cut -d' ' -f1)
NOW=$(stat -c %a "$FIXTURE" 2>/dev/null)
if [ -n "$WANT" ] && [ "$GOT" = "$WANT" ] && [ "$NOW" = "$MODE" ]; then
    mark pm-restore
else
    abort pm-restore "restore mismatch (want $WANT/$MODE, got $GOT/$NOW)"
fi

# pm-recover: a clean state has nothing to roll back. `recover --json` prints an
# empty list when no transaction is pending.
"$MANAGER" recover --json >/tmp/pm-recover.json 2>/tmp/pm-recover.err \
    || abort pm-recover "recover failed rc=$?"
[ "$(tr -d '[:space:]' </tmp/pm-recover.json)" = '[]' ] \
    || abort pm-recover "recover reported pending work"
mark pm-recover

echo 'HARNESS_CHECK pm-lifecycle-done PASS'
finish
RUNNER

chmod 0755 "$TESTS/package-lifecycle.sh" || fail runner-mode

cat >"/etc/systemd/system/$UNIT" <<'UNIT'
[Unit]
Description=SCOURGE VM package-manager lifecycle test (WIP harness)
Documentation=file:///opt/scourge/tests/package-lifecycle.sh
After=basic.target

[Service]
Type=oneshot
ExecStart=/opt/scourge/tests/package-lifecycle.sh
TimeoutStartSec=300
StandardOutput=journal+console
StandardError=journal+console

[Install]
WantedBy=multi-user.target
UNIT

ln -sfn "/etc/systemd/system/$UNIT" "$WANTS/$UNIT" || fail unit-enable
[ -x "$TESTS/package-lifecycle.sh" ] || fail runner-install
[ -f "$BUNDLE/manifest.json" ] || fail bundle-install
sync
echo 'P28_PREP_OK'
