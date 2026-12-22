#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Clean-image check runner (VM fidelity projection only). The only program
# this script ever executes is /media/tools/scenarios.sh on the read-only
# tools device; nothing on the USB update media is ever executed. The
# scenario name comes from the kernel command line (scourge.scenario=<name>),
# which the host launcher appends for vendor_command scenarios, and the run
# is reported with a terminating CLEAN_IMAGE_DONE rc=<n> line on the console.
set -u
# The vendor image does not forward service stdout to the serial console
# (journald ForwardToConsole is off), so the serial evidence is written
# directly to the kernel console the cmdline names.
exec >/dev/console 2>&1
export LC_ALL=C
export PATH=/bin:/sbin:/usr/bin:/usr/sbin

scenario=
tools_id=
for token in $(cat /proc/cmdline 2>/dev/null); do
    case "$token" in
        scourge.scenario=*) scenario=${token#scourge.scenario=} ;;
        scourge.tools_id=*) tools_id=${token#scourge.tools_id=} ;;
    esac
done

# No scenario requested on this boot: nothing to run.
[ -n "$scenario" ] || exit 0
echo "CLEAN_IMAGE_START scenario=$scenario"
case "$tools_id" in
    ''|*[!0-9a-f]*)
        echo "HARNESS_BLOCKED $scenario: no valid scourge.tools_id on the kernel command line"
        echo "CLEAN_IMAGE_DONE rc=1"
        exit 1
        ;;
esac
if [ "${#tools_id}" -ne 64 ]; then
    echo "HARNESS_BLOCKED $scenario: invalid scourge.tools_id length"
    echo "CLEAN_IMAGE_DONE rc=1"
    exit 1
fi
case "$scenario" in
    *[!a-z0-9-]*|''|-*)
        echo "HARNESS_BLOCKED invalid scourge.scenario name on the kernel command line"
        echo "CLEAN_IMAGE_DONE rc=1"
        exit 1
        ;;
esac

# Mount the tools device read-only (same sd? loop as the research bootstrap
# in harness/config.py). The USB update media never carries scenarios.sh, so
# it is skipped by the marker check below and is never executed.
modprobe ehci-pci 2>/dev/null || true
modprobe usb-storage 2>/dev/null || true
modprobe sd_mod 2>/dev/null || true
mkdir -p /media/tools
found=0
attempt=0
while [ "$attempt" -lt 20 ] && [ "$found" = 0 ]; do
    attempt=$((attempt + 1))
    for dev in /dev/sd? /dev/sd?1; do
        [ -b "$dev" ] || continue
        mount -o ro "$dev" /media/tools 2>/dev/null || continue
        if [ -f /media/tools/scenarios.sh ] && [ -f /media/tools/manifest.json ] \
            && grep -q "\"build_id\": \"$tools_id\"" /media/tools/manifest.json; then
            found=1
            break
        fi
        umount /media/tools 2>/dev/null || true
    done
    [ "$found" = 1 ] || sleep 1
done

if [ "$found" = 1 ]; then
    HARNESS_PROFILE=research /bin/bash /media/tools/scenarios.sh "$scenario"
    rc=$?
else
    echo "HARNESS_BLOCKED $scenario: no tools device carrying scenarios.sh"
    rc=77
fi
echo "CLEAN_IMAGE_DONE rc=$rc"
exit "$rc"
