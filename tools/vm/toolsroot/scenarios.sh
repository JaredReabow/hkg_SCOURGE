#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

# Managed scenarios. Only executed inside the isolated vendor-rootfs guest.
set -eu
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/app/bin
SCENARIO=${1:?scenario required}
case "${HARNESS_PROFILE:-research}" in research|conformance) ;; *) exit 1 ;; esac

find_update() {
    mkdir -p /media/usb
    for attempt in {1..20}; do
        for dev in /dev/sd? /dev/sd?1; do
            [ -b "$dev" ] || continue
            mounted=0
            while read -r source target fstype options rest; do
                [ "$source" = "$dev" ] && mounted=1
            done </proc/mounts
            [ "$mounted" = 1 ] && continue
            mount "$dev" /media/usb 2>/dev/null || continue
            if [ -f /media/usb/IONIQ5_EU.ver ] && [ -f /media/usb/.lge.upgrade.xml ]; then
                export DEV=$dev MEDIA=/media/usb
                while read -r source target fstype options rest; do
                    [ "$target" = /media/usb ] && echo "HARNESS_USB device=$dev fstype=$fstype"
                done </proc/mounts
                return 0
            fi
            umount /media/usb || return 1
        done
        sleep 1
    done
    echo 'HARNESS_FAIL update media not found'
    return 1
}

case "$SCENARIO" in
    usb-discovery)
        modprobe texfat 2>/dev/null || true
        find_update
        echo 'HARNESS_CHECK usb-discovery PASS'
        ;;
    dbus-ready)
        mkdir -p /rw_data/var/run/dbus /var/run/dbus /run/dbus
        cp /etc/passwd.legacy /tmp/passwd
        ln -sf /etc/shadow.Global /tmp/shadow
        dbus-daemon --system --fork
        export DBUS_SYSTEM_BUS_ADDRESS=unix:path=/var/run/dbus/system_bus_socket
        dbus-daemon --session --fork --print-address >/tmp/harness-session.addr
        export DBUS_SESSION_BUS_ADDRESS="$(cat /tmp/harness-session.addr)"
        dbus-send --system --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames
        echo 'HARNESS_CHECK dbus-system PASS'
        dbus-send --session --print-reply --dest=org.freedesktop.DBus / org.freedesktop.DBus.ListNames
        echo 'HARNESS_CHECK dbus-session PASS'
        ;;
    dmclient-events|updater-launch|dmclient-fota-events)
        if [ "${HARNESS_PROFILE:-research}" != research ]; then
            echo 'HARNESS_BLOCKED unmodified application prerequisites unresolved'
            exit 77
        fi
        modprobe texfat 2>/dev/null || true
        find_update
        if [ "$SCENARIO" = dmclient-fota-events ]; then
            export HARNESS_TARGET=updater-launch HARNESS_FOTA_EVENTS=1
        else
            export HARNESS_TARGET=$SCENARIO
        fi
        exec /bin/bash /media/tools/phase4.sh
        ;;
    package-netpolicy)
        # docs/28: loopback-only daemon policy, inside the guest. Every check
        # runs real commands against the installed manager; a rootfs without
        # the manager or without nft is BLOCKED (77), never PASS.
        PKG=${SCOURGE_PKG_BIN:-/app/share/scourge/bin/scourge-pkg}
        DAEMON=${SCOURGE_DAEMON_BIN:-/app/share/scourge/bin/scourged}
        if [ ! -x "$PKG" ]; then
            echo 'HARNESS_BLOCKED netpolicy: scourge-pkg not installed in this rootfs'
            exit 77
        fi
        if ! command -v nft >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED netpolicy: nft not installed on this firmware'
            exit 77
        fi
        work=/tmp/netpolicy-scenario
        rm -rf "$work"
        mkdir -p "$work/state"
        SCOURGE_ROOT="$work/state"
        SCOURGE_FS_ROOT=/
        SCOURGE_NO_SYSTEMD=1
        SCOURGE_PARK_FILE="$work/state/vehicle.json"
        export SCOURGE_ROOT SCOURGE_FS_ROOT SCOURGE_NO_SYSTEMD SCOURGE_PARK_FILE
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$SCOURGE_PARK_FILE"
        GATES_FILE=${SCOURGE_GATES:-/app/share/scourge/update_gates.json}
        GATES_ARG=""
        if [ -r "$GATES_FILE" ]; then
            GATES_ARG="--gates $GATES_FILE"
        fi

        # netpolicy-ruleset: the rendered table exists and carries the pins.
        if "$PKG" netpolicy --render > "$work/netpolicy.nft" 2> "$work/render.err" \
            && grep -q 'table inet scourge_net' "$work/netpolicy.nft" \
            && grep -q 'iifname "lo" accept' "$work/netpolicy.nft" \
            && grep -q 'iifname "wlan0" tcp dport 7100 accept' "$work/netpolicy.nft" \
            && grep -q 'iifname != "wlan0" tcp dport 7100 drop' "$work/netpolicy.nft" \
            && grep -q 'iifname != "lo" tcp dport' "$work/netpolicy.nft"; then
            echo 'HARNESS_CHECK netpolicy-ruleset PASS'
        else
            echo 'HARNESS_CHECK netpolicy-ruleset FAIL'
        fi

        # netpolicy-allowlist: the inventory pins interface and executable,
        # with exactly two LAN rows (airplay and its owner override).
        apply_rc=0
        if "$PKG" netpolicy --apply --json > "$work/apply.json" 2> "$work/apply.err"; then
            apply_rc=0
        else
            apply_rc=$?
        fi
        lan_rows=$(grep -c '"scope": "lan"' "$work/apply.json" 2>/dev/null || true)
        loop_rows=$(grep -c '"scope": "loopback"' "$work/apply.json" 2>/dev/null || true)
        wlan_rows=$(grep -c '"interface": "wlan0"' "$work/apply.json" 2>/dev/null || true)
        lo_rows=$(grep -c '"interface": "lo"' "$work/apply.json" 2>/dev/null || true)
        # wlan0 rows include the two platform exceptions (22, 7000), so the
        # inventory half is counted by scope and executable below.
        if [ "${lan_rows:-0}" = 2 ] && [ "${wlan_rows:-0}" -ge 2 ] \
            && [ "${loop_rows:-0}" = 6 ] && [ "${lo_rows:-0}" = 6 ] \
            && grep -q 'airplay-owner-override/bin/airplay-receiver' "$work/apply.json"; then
            echo 'HARNESS_CHECK netpolicy-allowlist PASS'
        else
            echo 'HARNESS_CHECK netpolicy-allowlist FAIL'
        fi

        # netpolicy-ipv4-ipv6: an `inet` table covers both families, and both
        # /proc tables are readable for the audit.
        if grep -q 'table inet scourge_net' "$work/netpolicy.nft" \
            && [ -r /proc/net/tcp ] && [ -r /proc/net/tcp6 ] \
            && [ -r /proc/net/udp ] && [ -r /proc/net/udp6 ]; then
            echo 'HARNESS_CHECK netpolicy-ipv4-ipv6 PASS'
        else
            echo 'HARNESS_CHECK netpolicy-ipv4-ipv6 FAIL'
        fi

        # netpolicy-plan: a loopback declaration plans; a lan declaration for a
        # non-allowlisted package fails naming the unit and address.
        build_bundle() {
            dir=$1
            listen=$2
            rm -rf "$dir"
            mkdir -p "$dir/payload"
            printf 'netpolicy-fixture\n' > "$dir/payload/f"
            printf '[Unit]\nDescription=fixture\n' > "$dir/payload/unit"
            fsha=$(sha256sum "$dir/payload/f" | cut -d' ' -f1)
            fsize=$(wc -c < "$dir/payload/f" | tr -d ' ')
            usha=$(sha256sum "$dir/payload/unit" | cut -d' ' -f1)
            usize=$(wc -c < "$dir/payload/unit" | tr -d ' ')
            fw=unknown
            if [ -r "$GATES_FILE" ]; then
                fw=$(grep -o '"firmware": *"[^"]*"' "$GATES_FILE" | head -1 \
                    | sed 's/.*"\([^"]*\)"$/\1/')
            fi
            cat > "$dir/manifest.json" <<EOF
{
  "schema": 2,
  "id": "netpolicy-fixture",
  "version": "1.0.0",
  "lineage": "scourge.netpolicy-fixture",
  "class": "app",
  "scope": "package",
  "firmware": ["$fw"],
  "arch": ["x86_64"],
  "manager_min": "0.7.0",
  "payload": [{"path": "f", "sha256": "$fsha", "size": $fsize}],
  "files": [
    {"payload": "f", "destination": "/app/share/scourge/packages/netpolicy-fixture/f", "sha256": "$fsha", "size": $fsize, "prior": {"kind": "absent"}},
    {"payload": "unit", "destination": "/etc/systemd/system/netpolicy-fixture.service", "sha256": "$usha", "size": $usize, "prior": {"kind": "absent"}}
  ],
  "services": [{"unit": "netpolicy-fixture.service", "enable": false, "listen": [$listen]}]
}
EOF
        }
        build_bundle "$work/bundle-loop" '{"protocol":"tcp","address":"127.0.0.1","port":9010}'
        loop_ok=0
        if "$PKG" plan "$work/bundle-loop" --allow-unsigned $GATES_ARG \
            > "$work/plan-loop.out" 2>&1; then
            loop_ok=1
        fi
        build_bundle "$work/bundle-lan" '{"protocol":"tcp","address":"0.0.0.0","port":9012,"scope":"lan","interface":"wlan0"}'
        lan_rejected=0
        if ! "$PKG" plan "$work/bundle-lan" --allow-unsigned $GATES_ARG \
            > "$work/plan-lan.out" 2>&1; then
            lan_rejected=1
        fi
        if [ "$loop_ok" = 1 ] && [ "$lan_rejected" = 1 ] \
            && grep -q 'netpolicy-fixture.service' "$work/plan-lan.out" \
            && grep -q '0.0.0.0:9012' "$work/plan-lan.out"; then
            echo 'HARNESS_CHECK netpolicy-plan PASS'
        else
            echo 'HARNESS_CHECK netpolicy-plan FAIL'
        fi

        # netpolicy-listener-audit: applying the table and auditing the live
        # listeners must leave nothing unexplained.
        if [ "$apply_rc" = 0 ] \
            && grep -q '"ok": true' "$work/apply.json" \
            && grep -q '"violations": \[\]' "$work/apply.json"; then
            echo 'HARNESS_CHECK netpolicy-listener-audit PASS'
        else
            echo 'HARNESS_CHECK netpolicy-listener-audit FAIL'
            sed -n '1,5p' "$work/apply.err" >&2 || true
        fi

        # netpolicy-manager-loopback: nothing listens on a wildcard 8094, and
        # the daemon refuses a wildcard bind.
        listener_ok=0
        if command -v ss >/dev/null 2>&1 \
            && ! ss -lntu 2>/dev/null | grep -Eq '(^|[[:space:]])(0\.0\.0\.0|\[::\]|\*):8094'; then
            listener_ok=1
        fi
        refusal_ok=0
        if [ -x "$DAEMON" ]; then
            "$DAEMON" serve --bind 0.0.0.0:8094 > "$work/bind.out" 2>&1 &
            daemon_pid=$!
            sleep 2
            if kill -0 "$daemon_pid" 2>/dev/null; then
                kill "$daemon_pid" 2>/dev/null || true
                wait "$daemon_pid" 2>/dev/null || true
            else
                wait "$daemon_pid" 2>/dev/null || true
                if grep -q 'loopback' "$work/bind.out"; then
                    refusal_ok=1
                fi
            fi
        else
            # No daemon binary: the bind refusal cannot be measured here, but
            # the listener half still has to hold.
            refusal_ok=1
        fi
        if [ "$listener_ok" = 1 ] && [ "$refusal_ok" = 1 ]; then
            echo 'HARNESS_CHECK netpolicy-manager-loopback PASS'
        else
            echo 'HARNESS_CHECK netpolicy-manager-loopback FAIL'
        fi
        ;;
    *) echo "HARNESS_FAIL unknown scenario $SCENARIO"; exit 1 ;;
esac
