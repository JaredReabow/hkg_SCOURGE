#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Stage both release overlays into disposable trees and assert their contents.
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
ROOT=$(CDPATH= cd -- "$HERE/../.." && pwd)
TMP=$(mktemp -d "${TMPDIR:-/tmp}/scourge-overlay.XXXXXX")
trap 'rm -rf "$TMP"' EXIT
[ -x "$HERE/out/bin/scourged" ] || { echo "build the manager first" >&2; exit 1; }
mkdir -p "$TMP/ui/qml_eco3.0/component" "$TMP/ui/qml_eco3.0/HomeScreen" "$TMP/ui/scourge"
printf '// fixture\n' > "$TMP/ui/qml_eco3.0/component/ScourgeTile.qml"
printf '// fixture\n' > "$TMP/ui/qml_eco3.0/HomeScreen/ScourgePage.qml"
python3 "$ROOT/packages/scourge-ui/scripts/make_icons.py" >/dev/null
cp "$ROOT/packages/scourge-ui/artifacts/assets/scourge/"*.png "$TMP/ui/scourge/"

SCOURGE_UI_OVERLAY="$TMP/ui/qml_eco3.0" \
    sh "$HERE/scripts/stage_overlay.sh" toctou-v0.7 "$TMP/v07" >/dev/null
[ -x "$TMP/v07/app/share/scourge/bin/scourged" ]
[ -x "$TMP/v07/app/share/scourge/bin/scourge-pkg" ]
[ -x "$TMP/v07/app/share/scourge/bin/scourge-term" ]
[ -x "$TMP/v07/app/share/scourge/bin/scourge-launch" ]
[ -f "$TMP/v07/app/share/scourge/update_gates.json" ]
[ -f "$TMP/v07/etc/systemd/system/scourged.service" ]
[ -f "$TMP/v07/etc/systemd/system/scourge-term.service" ]
# WS1a: the boot probe is enabled with the manager; the recovery and rollback
# units ship as files and stay on-demand (no WantedBy=), because a rollback on
# every boot would hide a healthy manager behind a reverted-tree report.
[ -f "$TMP/v07/etc/systemd/system/scourge-recover.service" ]
[ -f "$TMP/v07/etc/systemd/system/scourge-manager-healthcheck.service" ]
[ -f "$TMP/v07/etc/systemd/system/scourge-manager-rollback.service" ]
[ -L "$TMP/v07/etc/systemd/system/multi-user.target.wants/scourge-manager-healthcheck.service" ]
[ ! -e "$TMP/v07/etc/systemd/system/multi-user.target.wants/scourge-recover.service" ]
[ ! -e "$TMP/v07/etc/systemd/system/multi-user.target.wants/scourge-manager-rollback.service" ]
# WS1a §1/§4: every recovery unit execs the image-baked factory binary -- never
# the selector, never a generation, never `current`. The probe carries the 120 s
# readiness clock and the daemon keeps its restart policy.
for unit in scourge-recover scourge-manager-healthcheck scourge-manager-rollback; do
    path="$TMP/v07/etc/systemd/system/$unit.service"
    grep -q '/app/share/scourge/factory/bin/scourge-pkg' "$path" || {
        echo "FAIL: $unit does not exec the factory binary" >&2; exit 1; }
    if sed -e 's/#.*//' "$path" | grep -qE 'current|scourge-launch'; then
        echo "FAIL: $unit resolves the selector instead of the factory tree" >&2; exit 1
    fi
done
grep -q -- '--budget 120' \
    "$TMP/v07/etc/systemd/system/scourge-manager-healthcheck.service"
grep -q '^After=scourged.service$' \
    "$TMP/v07/etc/systemd/system/scourge-manager-healthcheck.service"
grep -q '^Wants=scourged.service$' \
    "$TMP/v07/etc/systemd/system/scourge-manager-healthcheck.service"
grep -q 'self revert --approve' \
    "$TMP/v07/etc/systemd/system/scourge-manager-rollback.service"
grep -q '^Restart=on-failure$' "$TMP/v07/etc/systemd/system/scourged.service"
[ -f "$TMP/v07/app/share/AppHomeScreen/qml_eco3.0/component/ScourgeTile.qml" ]
[ -f "$TMP/v07/app/share/AppHomeScreen/scourge/scourge_icon_n.png" ]
[ -x "$TMP/v07/app/share/scourge/scripts/netpolicy_probe.sh" ]
[ -f "$TMP/v07/app/share/scourge/netpolicy/netpolicy.conf.example" ]
[ ! -e "$TMP/v07/app/share/scourge/bin/scourge-micomd" ]
# WS1a §1: the factory tree the recovery units exec exists at the literal path
# in their ExecStart, with its own pinned record -- a unit that cannot find it
# is skipped by ConditionPathExists, and the recovery lane would be inert.
[ -x "$TMP/v07/app/share/scourge/factory/bin/scourge-pkg" ]
[ -x "$TMP/v07/app/share/scourge/factory/bin/scourged" ]
[ -f "$TMP/v07/app/share/scourge/factory/manager.json" ]
# WS1a: the staged tree carries its factory record, and the launcher verifies
# it against the real layout (scripts/, netpolicy/, update_gates.json) instead
# of reporting pinned=false or refusing with 18.
[ -f "$TMP/v07/app/share/scourge/manager.json" ]
# The manifest names the probe and the rollback, so `self status` and a
# generation's unit-set comparison see the units this release installs.
grep -q '"scourge-manager-healthcheck.service"' "$TMP/v07/app/share/scourge/manager.json"
grep -q '"scourge-manager-rollback.service"' "$TMP/v07/app/share/scourge/manager.json"
SCOURGE_ROOT="$TMP/state-v07" SCOURGE_FS_ROOT="$TMP/v07" \
    "$HERE/out/bin/scourge-pkg" self status | grep -q '^factory=.*pinned=true$'
# The selector resolves into the factory tree, never into the staged overlay's
# own bin/ (that directory only carries the launcher).
for role in scourged scourge-pkg scourge-term; do
    resolved=$(SCOURGE_ROOT="$TMP/state-v07" SCOURGE_FS_ROOT="$TMP/v07" \
        "$HERE/out/bin/scourge-launch" --resolve "$role")
    [ "$resolved" = "$TMP/v07/app/share/scourge/factory/bin/$role" ] || {
        echo "FAIL: $role resolved to $resolved" >&2; exit 1; }
done

sh "$HERE/scripts/stage_overlay.sh" unsigned-v0.3 "$TMP/v03" >/dev/null
[ -x "$TMP/v03/app/share/scourge/bin/scourge-micomd" ]
[ -x "$TMP/v03/app/share/scourge/bin/scourge-logd" ]
[ -f "$TMP/v03/app/share/scourge/micom.json.example" ]
[ -f "$TMP/v03/etc/systemd/system/scourge-micomd.service" ]
[ -x "$TMP/v03/app/share/scourge/bin/scourge-launch" ]
[ -f "$TMP/v03/app/share/scourge/manager.json" ]
resolved=$(SCOURGE_ROOT="$TMP/state-v03" SCOURGE_FS_ROOT="$TMP/v03" \
    "$HERE/out/bin/scourge-launch" --resolve scourge-logd)
[ "$resolved" = "$TMP/v03/app/share/scourge/factory/bin/scourge-logd" ] || {
    echo "FAIL: scourge-logd resolved to $resolved" >&2; exit 1; }
[ -x "$TMP/v03/app/share/scourge/factory/bin/scourge-pkg" ]
[ ! -e "$TMP/v03/app/share/scourge/bin/scourged" ]
echo "PASS: TOCTOU V0.7 and Unsigned V0.3 overlays stage the expected set"
