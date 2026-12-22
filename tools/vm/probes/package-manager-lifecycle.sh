#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

# Mode V preparation for package-manager-lifecycle.
#
# Offline/VM harness, not car-validated. The lifecycle path passed in the
# fidelity VM; the A2 adoption/migration/inverse path runs in the same harness.
# This prep runs in the research shell before the systemd handoff. It mounts the
# payload stick, refuses to continue without the manager guest fixture and the
# synthetic test bundle, installs the synthetic legacy battery fixture, the
# A2 catalog/bundle, /opt/scourge/tests/package-lifecycle.sh plus
# scourge-package-test.service, enables the unit with a multi-user.target.wants
# link, and prints P28_PREP_OK. Every refusal prints one
# ``P30_PREP_FAIL <reason>`` line and exits 1, so a missing fixture fails the
# scenario closed instead of looking like a boot-only pass. No OEM bytes or
# hashes are committed; the guest touches the image's own host QML only inside
# the disposable overlay.
#
# Payload layout (all synthetic, supplied by the P4.3/P1.11 lane):
#   scourge-tests/bundle/manifest.json  schema-2 directory bundle, unsigned
#   scourge-tests/gates.json            synthetic manager gate table
#   scourge-tests/pre-image             original bytes of the restored fixture
#   scourge-tests/migrate/              synthetic A2 legacy fixture: the new
#                                       bundle, the catalog template (host QML
#                                       hash filled from the image at runtime),
#                                       daemon/unit/owner data/restore source
#
# Manager guest fixture contract (P1.11):
#   $SCOURGE_GUEST_MANAGER_DIR/bin/scourge-pkg   (default /opt/scourge/manager)
# The scenario runs the manager from the payload (or a baked image fixture) and
# asserts the lifecycle plus the A2 adoption/migration/inverse in the guest.
set -u
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/app/bin

STICK=/media/package
MANAGER_DIR=${SCOURGE_GUEST_MANAGER_DIR:-/opt/scourge/manager}
MANAGER=$MANAGER_DIR/bin/scourge-pkg
TESTS=/opt/scourge/tests
FIXTURE=/rw_data/lifecycle-fixture/fixture.txt
UNIT=scourge-package-test.service
WANTS=/etc/systemd/system/multi-user.target.wants
MIGRATE=$STICK/scourge-tests/migrate
MIGRATE_BUNDLE=$TESTS/migrate-bundle
SCOURGE_ROOT=/rw_data/scourge
LEGACY_SERVICE=battery-daemon.service
LEGACY_DAEMON=/rw_data/battery/battery_daemon
LEGACY_UNIT=/etc/systemd/system/$LEGACY_SERVICE
LEGACY_OWNER=/rw_data/battery/state/owner.json
LEGACY_RESTORE=/rw_data/battery/backup/latest/Advanced.qml
HOST_QML=/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml

fail() {
    echo "P30_PREP_FAIL $1"
    exit 1
}

mount_stick() {
    mkdir -p "$STICK"
    # The vendor boot path mounts the payload before it runs this prep; do not
    # stack a second mount of the same device on the same directory.
    if grep -qs " $STICK " /proc/mounts \
        && [ -f "$STICK/scourge-tests/bundle/manifest.json" ]; then
        return 0
    fi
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
# The A2 adoption/migration fixture is part of the payload contract now: a
# stale stick must refuse before the prep writes any guest state.
[ -f "$MIGRATE/bundle/manifest.json" ] || fail migrate-bundle-missing
[ -f "$MIGRATE/legacy_catalog.json.in" ] || fail migrate-catalog-missing
[ -f "$MIGRATE/legacy/battery_daemon" ] || fail migrate-legacy-daemon-missing
[ -f "$MIGRATE/legacy/battery-daemon.service" ] || fail migrate-legacy-unit-missing
[ -f "$MIGRATE/legacy/owner.json" ] || fail migrate-owner-data-missing
[ -f "$MIGRATE/legacy/Advanced.qml" ] || fail migrate-restore-missing
# P1.11 manager guest fixture. An image that bakes the manager still wins; a
# clean image without one takes the manager tree the payload stick carries, so
# the lifecycle can run against the build under test instead of a stale image
# binary. The guest hash is printed so the evidence names the exact binary.
if [ ! -x "$MANAGER" ]; then
    stick_manager=$STICK/scourge-tests/manager
    [ -x "$stick_manager/bin/scourge-pkg" ] \
        || fail "manager-guest-fixture-missing path=$MANAGER"
    mkdir -p "$MANAGER_DIR" || fail manager-directory
    cp -R "$stick_manager/." "$MANAGER_DIR/" || fail manager-copy
    chmod 0755 "$MANAGER_DIR/bin/"* 2>/dev/null || true
    [ -x "$MANAGER" ] || fail "manager-guest-fixture-missing path=$MANAGER"
fi
echo "P30_NOTE manager-sha256=$(sha256sum "$MANAGER" | cut -d' ' -f1)"

# The vendor SMACK setup sets onlycap=Privileged on this projection, so a
# process with the default "_" label has no capabilities even when CapEff says
# so. Label the payload manager with the privileged exec label when the
# vendor's chsmack can do it; the manager then keeps its own SMACK64 backup.
if command -v getfattr >/dev/null 2>&1; then
    getfattr -d -m - /sbin/chsmack 2>&1 | sed 's/^/P30_CHSMACK_XATTR /' || true
fi
i=0
while [ -n "$(cat /sys/fs/smackfs/onlycap 2>/dev/null)" ] && [ "$i" -lt 10 ]; do
    sleep 1
    i=$((i+1))
done
echo "P30_NOTE prep-onlycap=$(cat /sys/fs/smackfs/onlycap 2>/dev/null)"
if [ -x /sbin/chsmack ]; then
    /sbin/chsmack -e Privileged "$MANAGER" >/tmp/pm-chsmack.log 2>&1 \
        && echo 'P30_NOTE manager-exec-label=Privileged' \
        || { echo 'P30_WARN chsmack-failed'; sed -n '1,3p' /tmp/pm-chsmack.log; }
fi

mkdir -p "$TESTS" "$TESTS/bundle" "$WANTS" || fail tests-directory
cp -R "$STICK/scourge-tests/bundle/." "$TESTS/bundle/" || fail bundle-copy
cp "$STICK/scourge-tests/gates.json" "$TESTS/gates.json" || fail gates-copy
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

# The fixture is a pre-existing file in the package's own /rw_data namespace,
# so the bundle replaces it with a declared prior. The vendor rootfs is
# remounted read-only after the boot and the manager's package policy rejects
# /opt, so /rw_data is the faithful writable target.
mkdir -p "$(dirname "$FIXTURE")" || fail fixture-directory
cp "$STICK/scourge-tests/pre-image" "$FIXTURE" || fail pre-image-copy
chmod 0644 "$FIXTURE" || fail pre-image-mode
sha256sum "$FIXTURE" | cut -d' ' -f1 >"$TESTS/pre.sha256" || fail pre-image-hash
stat -c %a "$FIXTURE" >"$TESTS/pre.mode" || fail pre-image-mode-read

# The synthetic fixture is host-built. Drop any SMACK64 label inherited from the
# projection's directory labeling: the manager preserves labels onto its backup,
# and this lab unit has no label-set privilege. The bytes and mode are what the
# restore check asserts.
if command -v getfattr >/dev/null 2>&1; then
    getfattr -d -m - "$FIXTURE" 2>&1 | sed 's/^/P30_XATTR /' || true
fi
if command -v setfattr >/dev/null 2>&1; then
    setfattr -x security.SMACK64 "$FIXTURE" 2>/dev/null \
        && echo 'P30_NOTE fixture-label-removed'
fi

# --- Mode V A2: synthetic legacy install, runtime-hashed host QML ----------
# The legacy battery install is the shape remove_migrated.rs captures: the
# daemon under the inventory, its unit in /etc, owner data and a synthetic
# restore source. /app and /etc live on the p5 rootfs, so the prep remounts /
# rw for the fixture; the manager only remounts it if the image booted ro.
# The host QML is the image's own file: neither its bytes nor its hash is
# committed. The catalog is generated here from the runtime hash and mode.
if ! mount -o remount,rw / 2>/tmp/pm-remount.err; then
    echo 'P30_WARN remount-root-failed'
    sed -n '1,3p' /tmp/pm-remount.err
fi
if ! touch /etc/.scourge-write-test 2>/dev/null; then
    fail rootfs-read-only
fi
rm -f /etc/.scourge-write-test
echo "P30_NOTE root-mount=$(awk '$2 == "/" { print $4; exit }' /proc/mounts)"
[ -f "$HOST_QML" ] || fail "host-qml-missing path=$HOST_QML"
HOST_MODE=$(stat -c %a "$HOST_QML") || fail host-qml-stat
[ "$HOST_MODE" = 644 ] || fail "host-qml-mode=$HOST_MODE expected=644"
HOST_SHA=$(sha256sum "$HOST_QML" | cut -d' ' -f1)
echo "P30_NOTE host-qml-sha256=$HOST_SHA mode=$HOST_MODE"
mkdir -p /rw_data/battery/state /rw_data/battery/backup/latest || fail legacy-directory
install -m 0755 "$MIGRATE/legacy/battery_daemon" "$LEGACY_DAEMON" || fail legacy-daemon-copy
# /etc/systemd/system is a vendor partition that the boot's remount-fs flips
# read-only for a moment after the root remount; a bounded retry waits for the
# vendor's own remount to settle instead of racing it. The prior lifecycle prep
# wrote this directory a second later and succeeded.
i=0
while [ "$i" -lt 20 ]; do
    if install -m 0644 "$MIGRATE/legacy/battery-daemon.service" "$LEGACY_UNIT" \
        2>/tmp/pm-legacy-unit-copy.err; then
        break
    fi
    sleep 1
    i=$((i+1))
done
if [ ! -f "$LEGACY_UNIT" ]; then
    sed -n '1,3p' /tmp/pm-legacy-unit-copy.err
    fail legacy-unit-copy
fi
install -m 0640 "$MIGRATE/legacy/owner.json" "$LEGACY_OWNER" || fail legacy-owner-copy
install -m 0644 "$MIGRATE/legacy/Advanced.qml" "$LEGACY_RESTORE" || fail legacy-restore-copy
rm -f /rw_data/battery/.scourge-battery-package
sha256sum "$LEGACY_DAEMON" | cut -d' ' -f1 >"$TESTS/legacy_daemon.sha256" \
    || fail legacy-daemon-hash
sha256sum "$LEGACY_UNIT" | cut -d' ' -f1 >"$TESTS/legacy_unit.sha256" \
    || fail legacy-unit-hash
sha256sum "$LEGACY_OWNER" | cut -d' ' -f1 >"$TESTS/legacy_owner.sha256" \
    || fail legacy-owner-hash
sha256sum "$HOST_QML" | cut -d' ' -f1 >"$TESTS/host_qml.sha256" || fail host-qml-hash
sed "s/@HOST_QML_SHA@/$HOST_SHA/g" "$MIGRATE/legacy_catalog.json.in" \
    >"$TESTS/legacy_catalog.json" || fail legacy-catalog-generate
if grep -q '@HOST_QML_SHA@' "$TESTS/legacy_catalog.json"; then
    fail legacy-catalog-placeholder
fi
mkdir -p "$SCOURGE_ROOT" "$MIGRATE_BUNDLE" || fail legacy-state-directory
cp "$TESTS/legacy_catalog.json" "$SCOURGE_ROOT/legacy_catalog.json" \
    || fail legacy-catalog-install
cp -R "$MIGRATE/bundle/." "$MIGRATE_BUNDLE/" || fail migrate-bundle-copy
systemctl daemon-reload >/dev/null 2>&1 || fail legacy-daemon-reload
# `enable` is only the boot-time link; the runner starts the unit explicitly and
# the adopt only records the live active state. A read-only wants directory is
# reported, not fatal, so the adoption/migration path still runs on this image.
if ! systemctl enable "$LEGACY_SERVICE" >/tmp/pm-legacy-enable.log 2>&1; then
    echo 'P30_WARN legacy-unit-enable-failed'
    sed -n '1,5p' /tmp/pm-legacy-enable.log
fi
if ! systemctl start "$LEGACY_SERVICE" 2>/tmp/pm-legacy-start.err; then
    sed -n '1,8p' /tmp/pm-legacy-start.err
    fail legacy-unit-start
fi
i=0
while [ "$i" -lt 10 ]; do
    systemctl is-active --quiet "$LEGACY_SERVICE" && break
    sleep 1
    i=$((i+1))
done
if ! systemctl is-active --quiet "$LEGACY_SERVICE"; then
    systemctl status "$LEGACY_SERVICE" 2>&1 | sed -n '1,12p'
    fail legacy-unit-not-active
fi
echo 'P30_NOTE legacy-unit=active'

cat >"$TESTS/package-lifecycle.sh" <<'RUNNER'
#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# Mode V lifecycle + A2 runner, offline/VM only and not car-validated.
# Executed by scourge-package-test.service as root after the systemd handoff. It
# drives the real manager CLI and prints one HARNESS_CHECK line per step on the
# console so the serial evidence maps to the scenario checks. Any failed step
# prints the remaining checks as FAIL and powers the guest off; it never reports
# a pass it did not observe. Every warning ID is read from the plan/remove dry
# run; none is hard-coded. The lifecycle uses the no-remount seam; the A2
# transactions let the manager remount / (the prep left it rw).
set -u
export PATH=/opt/scourge/manager/bin:/bin:/sbin:/usr/bin:/usr/sbin
export SCOURGE_ROOT=/rw_data/scourge
export SCOURGE_FS_ROOT=/
export SCOURGE_GATES=/opt/scourge/tests/gates.json
export SCOURGE_NO_REMOUNT=1

TESTS=/opt/scourge/tests
BUNDLE=$TESTS/bundle
FIXTURE=/rw_data/lifecycle-fixture/fixture.txt
MANAGER=/opt/scourge/manager/bin/scourge-pkg
RECEIPT=$SCOURGE_ROOT/state/receipts/last.json
ID=
TRUST=
REMAINING="pm-plan pm-install pm-receipt pm-reboot pm-remove pm-restore pm-recover pm-adopt pm-migrate pm-inverse"
# The sidecar records the run's mode/profile from the harness environment; the
# defaults are the vendor/research values this scenario always used. The
# scenario arm passes SCOURGE_LIFECYCLE_PROFILE from HARNESS_PROFILE.
PROFILE=${SCOURGE_LIFECYCLE_PROFILE:-research}
MODE=${SCOURGE_LIFECYCLE_MODE:-vendor}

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
    # The boot-only vendor arm starts this unit from a live systemd and needs
    # the wrapper to print CLEAN_IMAGE_DONE afterwards; the compat handoff
    # still powers the guest off.
    if [ "${SCOURGE_LIFECYCLE_KEEP_RUNNING:-0}" != 1 ]; then
        systemctl poweroff -f 2>/dev/null || poweroff -f 2>/dev/null || true
    fi
    exit 0
}

abort() {
    echo "HARNESS_FAIL $1 ($2)"
    # A failed manager step is diagnosable from the serial log: echo the first
    # lines of its stderr before the remaining checks are reported FAIL.
    if [ -n "${3:-}" ] && [ -s "$3" ]; then
        sed -n '1,8p' "$3" >&2 || true
    fi
    for check in $REMAINING; do
        echo "HARNESS_CHECK $check FAIL"
    done
    finish
}

[ -x "$MANAGER" ] || abort pm-plan manager-cli-missing
[ -f "$BUNDLE/manifest.json" ] || abort pm-plan bundle-manifest-missing
# The apply gate requires a parked, known vehicle. This is a disposable
# fixture for the test root, not vehicle state read from a car.
mkdir -p "$SCOURGE_ROOT" || abort pm-plan state-root
printf '{"gear":"P","known":true,"age_ms":0}\n' >"$SCOURGE_ROOT/vehicle.json" \
    || abort pm-plan vehicle-state
echo "P31_NOTE runner-label=$(cat /proc/self/attr/current 2>/dev/null)"
echo "P31_NOTE caps-eff=$(grep '^CapEff' /proc/self/status | cut -d: -f2 | tr -d ' \t')"
echo "P31_NOTE onlycap=$(cat /sys/fs/smackfs/onlycap 2>/dev/null)"
if command -v getfattr >/dev/null 2>&1; then
    getfattr -d -m - "$FIXTURE" 2>&1 | sed 's/^/P31_XATTR /' || true
fi

ID=$(sed -n 's/^[[:space:]]*"id"[[:space:]]*:[[:space:]]*"\([^"]\{1,64\}\)".*/\1/p' \
    "$BUNDLE/manifest.json" | head -1)
[ -n "$ID" ] || abort pm-plan package-id-unreadable

# pm-plan: a dry-run plan with a consent fingerprint and the platform's warning
# set. `plan` writes nothing; its Hard warning IDs are what `apply` must accept
# one at a time.
"$MANAGER" plan "$BUNDLE" --allow-unsigned --json \
    >/tmp/pm-plan.json 2>/tmp/pm-plan.err \
    || abort pm-plan "plan failed rc=$?" /tmp/pm-plan.err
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
    || abort pm-install "apply failed rc=$?" /tmp/pm-apply.err
grep -q '^[[:space:]]*"status"[[:space:]]*:' /tmp/pm-apply.json \
    || abort pm-install apply-receipt-missing
mark pm-install

# pm-receipt: a fresh process reads the installed state and the durable receipt.
# The receipt records the trust decision the apply ran under and the accepted
# warning IDs; the trust decision also governs the remove step below.
"$MANAGER" status "$ID" --json >/tmp/pm-status.json 2>/tmp/pm-status.err \
    || abort pm-receipt "status failed rc=$?" /tmp/pm-status.err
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
    || abort pm-remove "remove failed rc=$?" /tmp/pm-remove.err
grep -q '^[[:space:]]*"status"[[:space:]]*:' /tmp/pm-remove.json \
    || abort pm-remove remove-receipt-missing
mark pm-remove

# pm-restore: the prior file is back byte-for-byte with its original mode.
WANT=$(cat "$TESTS/pre.sha256" 2>/dev/null)
RESTORE_MODE=$(cat "$TESTS/pre.mode" 2>/dev/null)
GOT=$(sha256sum "$FIXTURE" 2>/dev/null | cut -d' ' -f1)
NOW=$(stat -c %a "$FIXTURE" 2>/dev/null)
if [ -n "$WANT" ] && [ "$GOT" = "$WANT" ] && [ "$NOW" = "$RESTORE_MODE" ]; then
    mark pm-restore
else
    abort pm-restore "restore mismatch (want $WANT/$RESTORE_MODE, got $GOT/$NOW)"
fi

# pm-recover: a clean state has nothing to roll back. The current
# `recover --json` contract is an object whose `recovered` list is empty and
# whose upgrade replay is idle with no journal.
"$MANAGER" recover --json >/tmp/pm-recover.json 2>/tmp/pm-recover.err \
    || abort pm-recover "recover failed rc=$?" /tmp/pm-recover.err
if grep -q '"recovered"[[:space:]]*:[[:space:]]*\[[[:space:]]*\]' /tmp/pm-recover.json \
    && grep -q '"state"[[:space:]]*:[[:space:]]*"idle"' /tmp/pm-recover.json; then
    mark pm-recover
else
    abort pm-recover "recover reported pending work"
fi

# --- A2 adoption / migration / inverse (synthetic battery fixture) ----------
# The lifecycle checks above use the no-remount seam. The A2 transaction writes
# /etc and /app, so it lets the manager remount / itself; the prep already left
# / rw and recorded that. The synthetic legacy install follows
# remove_migrated.rs: daemon + unit + owner data + a runtime-hashed host QML.
a2() { ( unset SCOURGE_NO_REMOUNT; "$MANAGER" "$@" ); }

# --- P5.8 package-run sidecars ----------------------------------------------
# The guest has bash, sed, awk, sha256sum and base64 but no jq/python, so the
# writer parses the manager's pretty JSON and validates every value it embeds
# (digest, safe token, absolute guest path) before writing a document. A value
# that cannot be read fails the run; nothing is defaulted or fabricated.
# The managed-file digests and the post-migration host QML hash are captured at
# pm-migrate, while those files exist; the legacy restore hashes are read from
# the files the inverse actually restored and re-checked against the fixture
# digests. The sidecars are emitted after the inverse, so every check has its
# verdict before the documents claim PASS.
SIDECAR_DIR=/rw_data/lifecycle-fixture/sidecars

sidecar_field() { # <file> <key>: first string value for a top-level key
    sed -n "s/^[[:space:]]*\"$2\"[[:space:]]*:[[:space:]]*\"\([^\"]*\)\".*/\1/p" \
        "$1" 2>/dev/null | head -1
}

sidecar_sha_ok() {
    [ ${#1} -eq 64 ] || return 1
    case "$1" in *[!0-9a-f]*) return 1 ;; esac
    return 0
}

sidecar_token_ok() {
    [ -n "$1" ] || return 1
    case "$1" in *[!A-Za-z0-9._:-]*) return 1 ;; esac
    return 0
}

sidecar_path_ok() {
    case "$1" in
        /?*) ;;
        *) return 1 ;;
    esac
    case "$1" in *[!A-Za-z0-9._/-]*) return 1 ;; esac
    return 0
}

sidecar_warnings_json() { # one accepted warning value per line
    sidecar_first=1
    # The plan/remove loops always create the accepted-value file, even when
    # they accept nothing. A missing file means the writer is reading the wrong
    # path or the step did not run: fail closed instead of recording [].
    [ -f "$1" ] || return 1
    while IFS= read -r sidecar_value; do
        [ -n "$sidecar_value" ] || continue
        sidecar_token_ok "$sidecar_value" || return 1
        if [ "$sidecar_first" = 1 ]; then sidecar_first=0; else printf ', '; fi
        printf '"%s"' "$sidecar_value"
    done <"$1"
}

sidecar_hash_json() { # "<path> <sha256>" per line
    sidecar_first=1
    [ -f "$1" ] || return 1
    while read -r sidecar_path sidecar_digest; do
        sidecar_path_ok "$sidecar_path" || return 1
        sidecar_sha_ok "$sidecar_digest" || return 1
        if [ "$sidecar_first" = 1 ]; then sidecar_first=0; else printf ',\n'; fi
        printf '      "%s": "%s"' "$sidecar_path" "$sidecar_digest"
    done <"$1"
}

write_sidecars() {
    MIGRATE_DRY=$SIDECAR_DIR/migrate-dry.json
    INVERSE_DRY=$SIDECAR_DIR/inverse-dry.json
    MIGRATE_RECEIPT=$SIDECAR_DIR/migrated-receipt.json
    ADOPTION_RECEIPT=$SIDECAR_DIR/adoption-receipt.json
    INVERSE_APPLY=$SIDECAR_DIR/inverse-apply.json

    sidecar_token_ok "$MODE" || abort pm-inverse sidecar-mode
    sidecar_token_ok "$PROFILE" || abort pm-inverse sidecar-profile

    # The lifecycle bundle's id is not the migrated package: the sidecar names
    # the package the A2 bundle installs (the migration receipt's own id), and
    # the manifest hash is that bundle's, not the earlier lifecycle fixture's.
    PKG_ID=$(sidecar_field "$MIGRATE_BUNDLE/manifest.json" id)
    sidecar_token_ok "$PKG_ID" || abort pm-inverse sidecar-package-id
    [ "$(sidecar_field "$MIGRATE_RECEIPT" id)" = "$PKG_ID" ] \
        || abort pm-inverse sidecar-migrated-receipt-id
    [ "$(sidecar_field "$ADOPTION_RECEIPT" id)" = "$PKG_ID" ] \
        || abort pm-inverse sidecar-adoption-receipt-id
    PKG_VERSION=$(sidecar_field "$MIGRATE_BUNDLE/manifest.json" version)
    sidecar_token_ok "$PKG_VERSION" || abort pm-inverse sidecar-package-version
    [ "$(sidecar_field "$MIGRATE_RECEIPT" version)" = "$PKG_VERSION" ] \
        || abort pm-inverse sidecar-receipt-version-mismatch
    MANIFEST_SHA=$(cat "$SIDECAR_DIR/manifest.sha256" 2>/dev/null)
    sidecar_sha_ok "$MANIFEST_SHA" || abort pm-inverse sidecar-manifest-hash
    RECEIPT_MANIFEST=$(sidecar_field "$MIGRATE_RECEIPT" manifest_sha256)
    [ "$RECEIPT_MANIFEST" = "$MANIFEST_SHA" ] \
        || abort pm-inverse "sidecar-manifest-mismatch:$RECEIPT_MANIFEST"

    CATALOG_SET=$(sidecar_field "$MIGRATE_DRY" set_id)
    sidecar_token_ok "$CATALOG_SET" || abort pm-inverse sidecar-set-id
    [ "$(sidecar_field "$INVERSE_DRY" set_id)" = "$CATALOG_SET" ] \
        || abort pm-inverse sidecar-set-id-mismatch
    [ "$(sidecar_field "$MIGRATE_DRY" catalog_sha256)" = "$CATALOG_SHA" ] \
        || abort pm-inverse sidecar-catalog-sha-mismatch
    # The inverse view carries the set but not the catalog digest; the
    # migrated receipt's migration record is the authority for that value.
    [ "$(sidecar_field "$MIGRATE_RECEIPT" catalog_sha256)" = "$CATALOG_SHA" ] \
        || abort pm-inverse sidecar-migration-catalog-sha-mismatch

    MIGRATE_PLAN_ID=$(sidecar_field "$MIGRATE_DRY" plan_id)
    sidecar_token_ok "$MIGRATE_PLAN_ID" || abort pm-inverse sidecar-migrate-plan-id
    [ "$(sidecar_field "$MIGRATE_DRY" consent_fp)" = "$MIGRATE_FP" ] \
        || abort pm-inverse sidecar-migrate-consent-mismatch
    INVERSE_PLAN_ID=$(sidecar_field "$INVERSE_DRY" plan_id)
    sidecar_token_ok "$INVERSE_PLAN_ID" || abort pm-inverse sidecar-inverse-plan-id
    [ "$(sidecar_field "$INVERSE_DRY" consent_fp)" = "$INVERSE_FP" ] \
        || abort pm-inverse sidecar-inverse-consent-mismatch

    MIGRATE_PROVENANCE=$(sidecar_field "$MIGRATE_RECEIPT" provenance)
    [ "$MIGRATE_PROVENANCE" = manager ] \
        || abort pm-inverse "sidecar-migrate-provenance:$MIGRATE_PROVENANCE"
    ADOPT_PROVENANCE=$(sidecar_field "$ADOPTION_RECEIPT" provenance)
    [ "$ADOPT_PROVENANCE" = legacy-adopted ] \
        || abort pm-inverse "sidecar-inverse-provenance:$ADOPT_PROVENANCE"
    MIGRATE_TRUST=$(sidecar_field "$MIGRATE_RECEIPT" trust)
    sidecar_token_ok "$MIGRATE_TRUST" || abort pm-inverse sidecar-migrate-trust
    ADOPT_TRUST=$(sidecar_field "$ADOPTION_RECEIPT" trust)
    sidecar_token_ok "$ADOPT_TRUST" || abort pm-inverse sidecar-inverse-trust
    # The apply output is the transaction receipt; the inverse's own view is
    # the document that names the migration it inverts. Both are real run
    # output, and the view is the one that carries `migration_id`.
    INVERSE_MIGRATION_ID=$(sidecar_field "$INVERSE_DRY" migration_id)
    sidecar_token_ok "$INVERSE_MIGRATION_ID" \
        || abort pm-inverse sidecar-migration-id
    grep -q '"legacy_service_enabled"[[:space:]]*:[[:space:]]*true' \
        "$ADOPTION_RECEIPT" || abort pm-inverse sidecar-restored-service-disabled

    HOST_QML_POST=$(cat "$SIDECAR_DIR/host_qml.post.sha256" 2>/dev/null)
    sidecar_sha_ok "$HOST_QML_POST" || abort pm-inverse sidecar-host-qml-post
    HOST_QML_RESTORED=$(sha256sum "$HOST_QML" 2>/dev/null | cut -d' ' -f1)
    sidecar_sha_ok "$HOST_QML_RESTORED" \
        || abort pm-inverse sidecar-host-qml-restored
    [ "$HOST_QML_RESTORED" = "$(cat "$TESTS/host_qml.sha256" 2>/dev/null)" ] \
        || abort pm-inverse sidecar-host-qml-restore-mismatch

    : >"$SIDECAR_DIR/legacy.hashes" || abort pm-inverse sidecar-legacy-hash-file
    for sidecar_pair in \
        "$LEGACY_DAEMON:$TESTS/legacy_daemon.sha256" \
        "$LEGACY_UNIT:$TESTS/legacy_unit.sha256" \
        "$LEGACY_OWNER:$TESTS/legacy_owner.sha256" \
        "$HOST_QML:$TESTS/host_qml.sha256"; do
        sidecar_path=${sidecar_pair%:*}
        sidecar_want=$(cat "${sidecar_pair#*:}" 2>/dev/null)
        sidecar_sha=$(sha256sum "$sidecar_path" 2>/dev/null | cut -d' ' -f1)
        sidecar_sha_ok "$sidecar_sha" \
            || abort pm-inverse "sidecar-restore-hash:$sidecar_path"
        [ "$sidecar_sha" = "$sidecar_want" ] \
            || abort pm-inverse "sidecar-restore-mismatch:$sidecar_path"
        printf '%s %s\n' "$sidecar_path" "$sidecar_sha" \
            >>"$SIDECAR_DIR/legacy.hashes" \
            || abort pm-inverse sidecar-legacy-hash-write
    done

    if systemctl is-enabled --quiet "$LEGACY_SERVICE"; then
        SERVICE_ENABLED=true
    else
        SERVICE_ENABLED=false
    fi
    if systemctl is-active --quiet "$LEGACY_SERVICE"; then
        SERVICE_ACTIVE=true
    else
        SERVICE_ACTIVE=false
    fi
    [ "$SERVICE_ENABLED" = true ] && [ "$SERVICE_ACTIVE" = true ] \
        || abort pm-inverse sidecar-service-state

    # Derive port 8088 from the kernel's TCP tables (0x1F98 = 8088); the
    # synthetic fixture should not be listening, but the sidecar must report
    # what the guest observes rather than a hard-coded false.
    PORT_8088=false
    for sidecar_net in /proc/net/tcp /proc/net/tcp6; do
        [ -r "$sidecar_net" ] || continue
        if awk 'NR > 1 { split($2, field, ":"); if (toupper(field[2]) == "1F98" && $4 == "0A") { found = 1 } } END { exit(found ? 0 : 1) }' \
            "$sidecar_net" 2>/dev/null; then
            PORT_8088=true
        fi
    done

    INSTALLED_JSON=$(sidecar_hash_json "$SIDECAR_DIR/managed.hashes") \
        || abort pm-inverse sidecar-installed-hashes
    LEGACY_JSON=$(sidecar_hash_json "$SIDECAR_DIR/legacy.hashes") \
        || abort pm-inverse sidecar-legacy-hashes
    MIGRATE_WARNINGS=$(sidecar_warnings_json /tmp/pm-migrate-accepted.txt) \
        || abort pm-inverse sidecar-migrate-warnings
    INVERSE_WARNINGS=$(sidecar_warnings_json /tmp/pm-inverse-accepted.txt) \
        || abort pm-inverse sidecar-inverse-warnings

    cat >"$SIDECAR_DIR/package-result-migrate.json" <<EOF || abort pm-inverse sidecar-write-migrate
{
  "schema": 1,
  "case": "migrate-battery-synthetic",
  "mode": "$MODE",
  "profile": "$PROFILE",
  "car_validated": false,
  "package": {
    "id": "$PKG_ID",
    "version": "$PKG_VERSION",
    "manifest_sha256": "$MANIFEST_SHA"
  },
  "catalog": {
    "sha256": "$CATALOG_SHA",
    "key_id": null,
    "set_id": "$CATALOG_SET",
    "signed": false
  },
  "plan": {
    "plan_id": "$MIGRATE_PLAN_ID",
    "consent_fp": "$MIGRATE_FP",
    "warnings": [$MIGRATE_WARNINGS],
    "remove": false
  },
  "receipt": {
    "id": "$PKG_ID",
    "provenance": "$MIGRATE_PROVENANCE",
    "migration_id": null,
    "trust": "$MIGRATE_TRUST"
  },
  "hashes": {
    "installed": {
$INSTALLED_JSON
    },
    "legacy_restored": {
$LEGACY_JSON
    }
  },
  "service": {
    "unit": "$LEGACY_SERVICE",
    "enabled": $SERVICE_ENABLED,
    "active": $SERVICE_ACTIVE,
    "port_8088": $PORT_8088
  },
  "host_qml": {
    "path": "$HOST_QML",
    "sha256": "$HOST_QML_POST",
    "restore_sha256": "$HOST_QML_RESTORED"
  },
  "result": "PASS",
  "checks": {
    "pm-plan": "PASS",
    "pm-install": "PASS",
    "pm-receipt": "PASS",
    "pm-reboot": "PASS",
    "pm-remove": "PASS",
    "pm-restore": "PASS",
    "pm-recover": "PASS",
    "pm-adopt": "PASS",
    "pm-migrate": "PASS",
    "pm-inverse": "PASS"
  },
  "errors": []
}
EOF

    cat >"$SIDECAR_DIR/package-result-inverse.json" <<EOF || abort pm-inverse sidecar-write-inverse
{
  "schema": 1,
  "case": "inverse-battery-synthetic",
  "mode": "$MODE",
  "profile": "$PROFILE",
  "car_validated": false,
  "package": {
    "id": "$PKG_ID",
    "version": "$PKG_VERSION",
    "manifest_sha256": "$MANIFEST_SHA"
  },
  "catalog": {
    "sha256": "$CATALOG_SHA",
    "key_id": null,
    "set_id": "$CATALOG_SET",
    "signed": false
  },
  "plan": {
    "plan_id": "$INVERSE_PLAN_ID",
    "consent_fp": "$INVERSE_FP",
    "warnings": [$INVERSE_WARNINGS],
    "remove": true
  },
  "receipt": {
    "id": "$PKG_ID",
    "provenance": "$ADOPT_PROVENANCE",
    "migration_id": "$INVERSE_MIGRATION_ID",
    "trust": "$ADOPT_TRUST"
  },
  "hashes": {
    "installed": {
$INSTALLED_JSON
    },
    "legacy_restored": {
$LEGACY_JSON
    }
  },
  "service": {
    "unit": "$LEGACY_SERVICE",
    "enabled": $SERVICE_ENABLED,
    "active": $SERVICE_ACTIVE,
    "port_8088": $PORT_8088
  },
  "host_qml": {
    "path": "$HOST_QML",
    "sha256": "$HOST_QML_POST",
    "restore_sha256": "$HOST_QML_RESTORED"
  },
  "result": "PASS",
  "checks": {
    "pm-plan": "PASS",
    "pm-install": "PASS",
    "pm-receipt": "PASS",
    "pm-reboot": "PASS",
    "pm-remove": "PASS",
    "pm-restore": "PASS",
    "pm-recover": "PASS",
    "pm-adopt": "PASS",
    "pm-migrate": "PASS",
    "pm-inverse": "PASS"
  },
  "errors": []
}
EOF

    # Encode both documents before emitting either line: a first sidecar must
    # never be quoted from a run whose second document cannot be encoded.
    MIGRATE_B64=$(base64 "$SIDECAR_DIR/package-result-migrate.json" 2>/dev/null \
        | tr -d '\n') || abort pm-inverse sidecar-encode-migrate
    [ -n "$MIGRATE_B64" ] || abort pm-inverse sidecar-encode-migrate
    INVERSE_B64=$(base64 "$SIDECAR_DIR/package-result-inverse.json" 2>/dev/null \
        | tr -d '\n') || abort pm-inverse sidecar-encode-inverse
    [ -n "$INVERSE_B64" ] || abort pm-inverse sidecar-encode-inverse
    echo "P32_SIDECAR_B64 migrate-battery-synthetic $MIGRATE_B64"
    echo "P32_SIDECAR_B64 inverse-battery-synthetic $INVERSE_B64"
}

MIGRATE_BUNDLE=$TESTS/migrate-bundle
LEGACY_SERVICE=battery-daemon.service
CATALOG=$SCOURGE_ROOT/legacy_catalog.json
INSTALLED=$SCOURGE_ROOT/state/installed
LEGACY_DAEMON=/rw_data/battery/battery_daemon
LEGACY_UNIT=/etc/systemd/system/battery-daemon.service
LEGACY_OWNER=/rw_data/battery/state/owner.json
LEGACY_MARKER=/rw_data/battery/.scourge-battery-package
HOST_QML=/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml
RESTORE_SOURCE=/rw_data/battery/backup/latest/Advanced.qml
PACKAGE_DAEMON=/app/share/scourge/packages/battery/bin/battery_daemon
TILE_QML=/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/Tile.qml
PAGE_QML=/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/Page.qml
ICON=/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/assets/battery_icon_n.png

[ -f "$CATALOG" ] || abort pm-adopt "legacy catalog missing at $CATALOG"
[ -f "$MIGRATE_BUNDLE/manifest.json" ] || abort pm-adopt "migrate bundle missing at $MIGRATE_BUNDLE"

# pm-adopt: the approved adoption snapshots the legacy inventory, stops the
# writer and writes the adopted receipt under the package id.
a2 adopt battery.legacy --approve --json >/tmp/pm-adopt.json 2>/tmp/pm-adopt.err \
    || abort pm-adopt "adopt failed rc=$?" /tmp/pm-adopt.err
grep -q '"status"[[:space:]]*:[[:space:]]*"adopted"' /tmp/pm-adopt.json \
    || abort pm-adopt adopt-status-missing
[ -f "$INSTALLED/battery.json" ] || abort pm-adopt adoption-receipt-missing
grep -q '"provenance"[[:space:]]*:[[:space:]]*"legacy-adopted"' "$INSTALLED/battery.json" \
    || abort pm-adopt adoption-provenance-mismatch
if systemctl is-active --quiet "$LEGACY_SERVICE"; then
    abort pm-adopt legacy-service-still-active
fi
echo "P31_NOTE adoption-snapshot=$(sed -n 's/.*"snapshot"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' /tmp/pm-adopt.json | head -1)"
mark pm-adopt

# pm-migrate: the adoption already stopped the writer, but the migration
# snapshots the live service state it must restore. Re-enable and start the
# legacy unit so the snapshot captures active+enabled, exactly the precondition
# remove_migrated.rs migrates; the inverse then restores the same state.
systemctl enable "$LEGACY_SERVICE" >/dev/null 2>&1 || abort pm-migrate legacy-unit-enable
systemctl start "$LEGACY_SERVICE" 2>/tmp/pm-legacy-restart.err \
    || abort pm-migrate legacy-unit-restart /tmp/pm-legacy-restart.err
systemctl is-active --quiet "$LEGACY_SERVICE" || abort pm-migrate legacy-unit-not-active
CATALOG_SHA=$(sha256sum "$CATALOG" | cut -d' ' -f1)
[ ${#CATALOG_SHA} -eq 64 ] || abort pm-migrate catalog-sha-unreadable
a2 migrate --legacy battery.legacy --bundle "$MIGRATE_BUNDLE" --catalog "$CATALOG" \
    --catalog-sha256 "$CATALOG_SHA" --allow-unsigned --json \
    >/tmp/pm-migrate-dry.json 2>/tmp/pm-migrate-dry.err \
    || abort pm-migrate "migrate dry run failed rc=$?" /tmp/pm-migrate-dry.err
grep -q '"status"[[:space:]]*:[[:space:]]*"planned"' /tmp/pm-migrate-dry.json \
    || abort pm-migrate migrate-dry-status-missing
MIGRATE_FP=$(sed -n 's/^[[:space:]]*"consent_fp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    /tmp/pm-migrate-dry.json | head -1)
[ ${#MIGRATE_FP} -eq 64 ] || abort pm-migrate migrate-consent-fp-missing
awk "$PLAN_WARNINGS_AWK" /tmp/pm-migrate-dry.json >/tmp/pm-migrate-warnings.txt \
    || abort pm-migrate migrate-warnings-parse-failed
MIGRATE_WARN_ARGS=
MIGRATE_H1=
: >/tmp/pm-migrate-accepted.txt || abort pm-migrate migrate-accepted-file
while read -r warning_value warning_h1; do
    case "$warning_value" in
        warn-?*|*.*) ;;
        *) abort pm-migrate "migrate-warning-value-unexpected:$warning_value" ;;
    esac
    MIGRATE_WARN_ARGS="$MIGRATE_WARN_ARGS --accept-warning $warning_value"
    printf '%s\n' "$warning_value" >>/tmp/pm-migrate-accepted.txt \
        || abort pm-migrate migrate-accepted-write
    [ "$warning_h1" = 1 ] && MIGRATE_H1=--confirm-h1
done </tmp/pm-migrate-warnings.txt
a2 migrate --legacy battery.legacy --bundle "$MIGRATE_BUNDLE" --catalog "$CATALOG" \
    --catalog-sha256 "$CATALOG_SHA" --allow-unsigned --approve \
    $MIGRATE_WARN_ARGS $MIGRATE_H1 --consent-fp "$MIGRATE_FP" --json \
    >/tmp/pm-migrate.json 2>/tmp/pm-migrate.err \
    || abort pm-migrate "migrate failed rc=$?" /tmp/pm-migrate.err
grep -q '"status"[[:space:]]*:[[:space:]]*"ok"' /tmp/pm-migrate.json \
    || abort pm-migrate migrate-receipt-status-missing
grep -q '"action"[[:space:]]*:[[:space:]]*"apply"' /tmp/pm-migrate.json \
    || abort pm-migrate migrate-receipt-action-mismatch
[ -f "$INSTALLED/battery.json" ] || abort pm-migrate migrated-receipt-missing
grep -q '"migration"[[:space:]]*:' "$INSTALLED/battery.json" \
    || abort pm-migrate migration-record-missing
[ -x "$PACKAGE_DAEMON" ] || abort pm-migrate managed-daemon-missing
[ -f "$TILE_QML" ] || abort pm-migrate tile-qml-missing
[ -f "$PAGE_QML" ] || abort pm-migrate page-qml-missing
[ -f "$ICON" ] || abort pm-migrate icon-missing
grep -q 'ExecStart=/app/share/scourge/packages/battery/bin/battery_daemon' "$LEGACY_UNIT" \
    || abort pm-migrate managed-unit-not-installed
[ ! -e "$LEGACY_DAEMON" ] || abort pm-migrate legacy-daemon-not-retired
[ -f "$LEGACY_MARKER" ] || abort pm-migrate migration-marker-missing
if [ "$(sha256sum "$HOST_QML" | cut -d' ' -f1)" != "$(sha256sum "$RESTORE_SOURCE" | cut -d' ' -f1)" ]; then
    abort pm-migrate host-qml-restore-mismatch
fi
echo "P31_NOTE migration-record=$(sed -n 's/^[[:space:]]*"snapshot"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$INSTALLED/battery.json" | head -1)"

# The managed files exist only between migrate and the inverse: capture their
# actual digests and the post-migration host QML hash now. The sidecar writer
# uses these values after the inverse, when the managed files are gone.
mkdir -p "$SIDECAR_DIR" || abort pm-migrate sidecar-directory
: >"$SIDECAR_DIR/managed.hashes" || abort pm-migrate sidecar-hash-file
for sidecar_path in "$PACKAGE_DAEMON" "$LEGACY_UNIT" "$TILE_QML" "$PAGE_QML" \
    "$ICON"; do
    sidecar_sha=$(sha256sum "$sidecar_path" 2>/dev/null | cut -d' ' -f1)
    [ ${#sidecar_sha} -eq 64 ] \
        || abort pm-migrate "sidecar-hash-missing:$sidecar_path"
    printf '%s %s\n' "$sidecar_path" "$sidecar_sha" \
        >>"$SIDECAR_DIR/managed.hashes" || abort pm-migrate sidecar-hash-write
done
# The host QML is a migration mutation, not a package destination: its
# post-migration hash is recorded under host_qml, not hashes.installed.
sha256sum "$HOST_QML" 2>/dev/null | cut -d' ' -f1 \
    >"$SIDECAR_DIR/host_qml.post.sha256" || abort pm-migrate sidecar-host-qml-post
sha256sum "$MIGRATE_BUNDLE/manifest.json" | cut -d' ' -f1 \
    >"$SIDECAR_DIR/manifest.sha256" || abort pm-migrate sidecar-manifest-hash
cp "$INSTALLED/battery.json" "$SIDECAR_DIR/migrated-receipt.json" \
    || abort pm-migrate sidecar-receipt-copy
cp /tmp/pm-migrate-dry.json "$SIDECAR_DIR/migrate-dry.json" \
    || abort pm-migrate sidecar-dry-copy
cp /tmp/pm-migrate.json "$SIDECAR_DIR/migrate-apply.json" \
    || abort pm-migrate sidecar-apply-copy
mark pm-migrate

# pm-inverse: the migrated remove is one ordered plan. Its dry run is the
# consent document; every Hard warning is accepted by its own value, the
# consent fingerprint is replayed, and the plan must see the new unit active.
a2 remove battery --json --allow-unsigned >/tmp/pm-inverse-dry.json 2>/tmp/pm-inverse-dry.err \
    || abort pm-inverse "remove dry run failed rc=$?" /tmp/pm-inverse-dry.err
grep -q '"status"[[:space:]]*:[[:space:]]*"planned"' /tmp/pm-inverse-dry.json \
    || abort pm-inverse inverse-dry-status-missing
grep -q '"service_active"[[:space:]]*:[[:space:]]*true' /tmp/pm-inverse-dry.json \
    || abort pm-inverse migrated-service-not-active
INVERSE_FP=$(sed -n 's/^[[:space:]]*"consent_fp"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' \
    /tmp/pm-inverse-dry.json | head -1)
[ ${#INVERSE_FP} -eq 64 ] || abort pm-inverse inverse-consent-fp-missing
awk "$PLAN_WARNINGS_AWK" /tmp/pm-inverse-dry.json >/tmp/pm-inverse-warnings.txt \
    || abort pm-inverse inverse-warnings-parse-failed
INVERSE_WARN_ARGS=
INVERSE_H1=
: >/tmp/pm-inverse-accepted.txt || abort pm-inverse inverse-accepted-file
while read -r warning_value warning_h1; do
    case "$warning_value" in
        warn-?*|*.*) ;;
        *) abort pm-inverse "inverse-warning-value-unexpected:$warning_value" ;;
    esac
    INVERSE_WARN_ARGS="$INVERSE_WARN_ARGS --accept-warning $warning_value"
    printf '%s\n' "$warning_value" >>/tmp/pm-inverse-accepted.txt \
        || abort pm-inverse inverse-accepted-write
    [ "$warning_h1" = 1 ] && INVERSE_H1=--confirm-h1
done </tmp/pm-inverse-warnings.txt
a2 remove battery --approve --allow-unsigned --json \
    $INVERSE_WARN_ARGS $INVERSE_H1 --consent-fp "$INVERSE_FP" \
    >/tmp/pm-inverse.json 2>/tmp/pm-inverse.err \
    || abort pm-inverse "inverse failed rc=$?" /tmp/pm-inverse.err
grep -q '"status"[[:space:]]*:[[:space:]]*"ok"' /tmp/pm-inverse.json \
    || abort pm-inverse inverse-receipt-status-missing
grep -q '"action"[[:space:]]*:[[:space:]]*"remove"' /tmp/pm-inverse.json \
    || abort pm-inverse inverse-receipt-action-mismatch
for pair in \
    "$LEGACY_DAEMON:$TESTS/legacy_daemon.sha256" \
    "$LEGACY_UNIT:$TESTS/legacy_unit.sha256" \
    "$LEGACY_OWNER:$TESTS/legacy_owner.sha256" \
    "$HOST_QML:$TESTS/host_qml.sha256"; do
    path=${pair%:*}
    want=$(cat "${pair#*:}" 2>/dev/null)
    got=$(sha256sum "$path" 2>/dev/null | cut -d' ' -f1)
    [ -n "$want" ] && [ "$got" = "$want" ] \
        || abort pm-inverse "restore mismatch: $path (want $want got $got)"
done
[ ! -e "$LEGACY_MARKER" ] || abort pm-inverse migration-marker-remains
[ -f "$INSTALLED/battery.json" ] || abort pm-inverse adoption-receipt-missing
grep -q '"provenance"[[:space:]]*:[[:space:]]*"legacy-adopted"' "$INSTALLED/battery.json" \
    || abort pm-inverse adoption-provenance-mismatch
if grep -q '"migration"[[:space:]]*:' "$INSTALLED/battery.json"; then
    abort pm-inverse restored-receipt-still-migrated
fi
systemctl is-active --quiet "$LEGACY_SERVICE" || abort pm-inverse legacy-unit-not-active
systemctl is-enabled --quiet "$LEGACY_SERVICE" || abort pm-inverse legacy-unit-not-enabled
grep -q '"legacy_service_enabled"[[:space:]]*:[[:space:]]*true' "$INSTALLED/battery.json" \
    || abort pm-inverse restored-receipt-service-not-enabled
"$MANAGER" recover --json >/tmp/pm-inverse-recover.json 2>/tmp/pm-inverse-recover.err \
    || abort pm-inverse "recover failed rc=$?" /tmp/pm-inverse-recover.err
if grep -q '"recovered"[[:space:]]*:[[:space:]]*\[[[:space:]]*\]' /tmp/pm-inverse-recover.json \
    && grep -q '"state"[[:space:]]*:[[:space:]]*"idle"' /tmp/pm-inverse-recover.json; then
    :
else
    abort pm-inverse "recover reported pending work"
fi
cp /tmp/pm-inverse-dry.json "$SIDECAR_DIR/inverse-dry.json" \
    || abort pm-inverse sidecar-inverse-dry-copy
cp /tmp/pm-inverse.json "$SIDECAR_DIR/inverse-apply.json" \
    || abort pm-inverse sidecar-inverse-apply-copy
cp "$INSTALLED/battery.json" "$SIDECAR_DIR/adoption-receipt.json" \
    || abort pm-inverse sidecar-adoption-receipt-copy
write_sidecars
mark pm-inverse

echo 'HARNESS_CHECK pm-lifecycle-done PASS'
finish
RUNNER

chmod 0755 "$TESTS/package-lifecycle.sh" || fail runner-mode

cat >"/etc/systemd/system/$UNIT" <<UNIT
[Unit]
Description=SCOURGE VM package-manager lifecycle test (WIP harness)
Documentation=file:///opt/scourge/tests/package-lifecycle.sh
After=basic.target

[Service]
Type=oneshot
# The manager preserves the fixture's SMACK64 label onto its backup;
# this projection's default service caps drop CAP_MAC_ADMIN. Keep the
# standard set and add it explicitly.
CapabilityBoundingSet=CAP_CHOWN CAP_DAC_OVERRIDE CAP_DAC_READ_SEARCH CAP_FOWNER CAP_FSETID CAP_KILL CAP_SETGID CAP_SETUID CAP_SETPCAP CAP_LINUX_IMMUTABLE CAP_NET_BIND_SERVICE CAP_NET_BROADCAST CAP_NET_ADMIN CAP_NET_RAW CAP_IPC_LOCK CAP_IPC_OWNER CAP_SYS_MODULE CAP_SYS_RAWIO CAP_SYS_CHROOT CAP_SYS_PTRACE CAP_SYS_PACCT CAP_SYS_ADMIN CAP_SYS_BOOT CAP_SYS_NICE CAP_SYS_RESOURCE CAP_SYS_TIME CAP_SYS_TTY_CONFIG CAP_MKNOD CAP_LEASE CAP_AUDIT_WRITE CAP_AUDIT_CONTROL CAP_SETFCAP CAP_MAC_OVERRIDE CAP_MAC_ADMIN CAP_SYSLOG CAP_WAKE_ALARM CAP_BLOCK_SUSPEND CAP_AUDIT_READ
Environment=SCOURGE_LIFECYCLE_KEEP_RUNNING=${SCOURGE_LIFECYCLE_KEEP_RUNNING:-0}
Environment=SCOURGE_LIFECYCLE_PROFILE=${SCOURGE_LIFECYCLE_PROFILE:-research}
Environment=SCOURGE_LIFECYCLE_MODE=${SCOURGE_LIFECYCLE_MODE:-vendor}
ExecStart=/opt/scourge/tests/package-lifecycle.sh
TimeoutStartSec=600
StandardOutput=journal+console
StandardError=journal+console

[Install]
WantedBy=multi-user.target
UNIT

ln -sfn "/etc/systemd/system/$UNIT" "$WANTS/$UNIT" || fail unit-enable
[ -x "$TESTS/package-lifecycle.sh" ] || fail runner-install
[ -f "$TESTS/bundle/manifest.json" ] || fail bundle-install
sync
echo 'P28_PREP_OK'
