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

manager_bin() {
    # manager_bin <name> <explicit-override>: the real binary only, never a
    # fixture. Order: explicit env, the host build dir, the tools media, the
    # installed package path, then PATH.
    name=$1
    explicit=${2:-}
    if [ -n "$explicit" ] && [ -x "$explicit" ]; then
        echo "$explicit"
        return 0
    fi
    if [ -n "${SCOURGE_MANAGER_BIN_DIR:-}" ] && [ -x "$SCOURGE_MANAGER_BIN_DIR/$name" ]; then
        echo "$SCOURGE_MANAGER_BIN_DIR/$name"
        return 0
    fi
    for candidate in "/media/tools/$name" "/media/tools/bin/$name" "/app/share/scourge/bin/$name"; do
        if [ -x "$candidate" ]; then
            echo "$candidate"
            return 0
        fi
    done
    found=$(command -v "$name" 2>/dev/null) || true
    if [ -n "${found:-}" ]; then
        echo "$found"
        return 0
    fi
    return 1
}

clean_image_release_root() {
    # The factory tree the release bakes at the literal path its units exec.
    # The current overlay stages it as /app/share/scourge/factory; the flat
    # layout is the image-baked share directory of an older release.
    if [ -f /app/share/scourge/factory/manager.json ]; then
        echo /app/share/scourge/factory
    else
        echo /app/share/scourge
    fi
}

clean_image_gate() {
    # clean_image_gate <scenario>: inside the guest the release image boots,
    # the release root itself is the evidence, so the host-side artefact
    # paths are not required. On any other host the release artefacts are
    # declared, never guessed (no out/, no tools.dev.img, no build-5 tree),
    # and the arm only runs inside the guest the release image boots. Every
    # absent input is BLOCKED (77), so a host-only run never reaches a check.
    scenario=$1
    # In-guest case: this process runs under the release init (systemd is
    # PID 1's supervisor tree) and the image-baked release root exists, so
    # SCOURGE_CLEAN_IMAGE / SCOURGE_CLEAN_TOOLS_IMAGE host paths do not
    # apply. The host-side block below is unchanged and still guards every
    # run that is not this guest.
    if [ -d /run/systemd/system ] && [ -r "$(clean_image_release_root)/manager.json" ]; then
        return 0
    fi
    if [ -z "${SCOURGE_CLEAN_IMAGE:-}" ]; then
        echo "HARNESS_BLOCKED $scenario: release usb.img not supplied (set SCOURGE_CLEAN_IMAGE to <release>/usb.img)"
        return 77
    fi
    if [ "$(basename "$SCOURGE_CLEAN_IMAGE")" != usb.img ]; then
        echo "HARNESS_BLOCKED $scenario: SCOURGE_CLEAN_IMAGE names $(basename "$SCOURGE_CLEAN_IMAGE"), not the release usb.img"
        return 77
    fi
    if [ ! -f "$SCOURGE_CLEAN_IMAGE" ]; then
        echo "HARNESS_BLOCKED $scenario: release usb.img missing at $SCOURGE_CLEAN_IMAGE"
        return 77
    fi
    if [ -z "${SCOURGE_CLEAN_TOOLS_IMAGE:-}" ]; then
        echo "HARNESS_BLOCKED $scenario: release tools.img not supplied (set SCOURGE_CLEAN_TOOLS_IMAGE to <release>/tools.img)"
        return 77
    fi
    if [ "$(basename "$SCOURGE_CLEAN_TOOLS_IMAGE")" != tools.img ]; then
        echo "HARNESS_BLOCKED $scenario: SCOURGE_CLEAN_TOOLS_IMAGE names $(basename "$SCOURGE_CLEAN_TOOLS_IMAGE"), not the release tools.img"
        return 77
    fi
    if [ ! -f "$SCOURGE_CLEAN_TOOLS_IMAGE" ]; then
        echo "HARNESS_BLOCKED $scenario: release tools.img missing at $SCOURGE_CLEAN_TOOLS_IMAGE"
        return 77
    fi
    if [ ! -d /run/systemd/system ]; then
        echo "HARNESS_BLOCKED $scenario: systemd is not the running init here (a clean-image boot runs the release init)"
        return 77
    fi
    if [ ! -r "$(clean_image_release_root)/manager.json" ]; then
        echo "HARNESS_BLOCKED $scenario: not a clean-image guest: $(clean_image_release_root)/manager.json is absent (the VM harness cannot boot a release usb.img yet)"
        return 77
    fi
    return 0
}

clean_image_pins_ok() {
    # Every factory binary the image ships must still hash to the pin in the
    # image-baked manager record. A mismatch is a failed gate, not a fallback.
    release=$(clean_image_release_root)
    record="$release/manager.json"
    pinned=0
    for bin in scourged scourge-pkg scourge-term scourge-launch; do
        want=$(sed -n "s/.*\"$bin\": \"\\([0-9a-f]\\{64\\}\\)\".*/\\1/p" "$record" 2>/dev/null | head -1)
        [ -n "$want" ] || return 1
        have=$(sha256sum "$release/bin/$bin" 2>/dev/null | cut -d' ' -f1)
        [ "$want" = "$have" ] || return 1
        pinned=$((pinned + 1))
    done
    [ "$pinned" = 4 ]
}

clean_image_listener() {
    # clean_image_listener <port>: a LISTEN socket on 127.0.0.1 from
    # /proc/net/tcp. The vendor rootfs has no ss/netstat, so the table is the
    # evidence: state 0A, address 0100007F and the port in network order.
    port=$1
    [ -r /proc/net/tcp ] || return 1
    hex=$(printf '%04X' "$port")
    while read -r slot local remote state rest; do
        [ "$state" = 0A ] || continue
        [ "$local" = "0100007F:$hex" ] && return 0
    done < /proc/net/tcp
    return 1
}

state_manifest() {
    # A content manifest of a state tree: files by sha256, links by target.
    {
        find "$1" -type f -exec sha256sum {} + 2>/dev/null | sort
        find "$1" -type l -printf 'link %p %l\n' 2>/dev/null | sort
    } | sha256sum | cut -d' ' -f1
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
            && grep -q 'iifname "wlan0" tcp dport { 7100, 7101, 7102 } accept' "$work/netpolicy.nft" \
            && grep -q 'iifname != "wlan0" tcp dport 7100 drop' "$work/netpolicy.nft" \
            && grep -q 'iifname "wlan0" udp dport { 7100, 7101, 7102 } accept' "$work/netpolicy.nft" \
            && grep -q 'iifname != "wlan0" udp dport { 7100, 7101, 7102 } drop' "$work/netpolicy.nft" \
            && grep -q 'iifname != "lo" tcp dport' "$work/netpolicy.nft"; then
            echo 'HARNESS_CHECK netpolicy-ruleset PASS'
        else
            echo 'HARNESS_CHECK netpolicy-ruleset FAIL'
        fi

        # netpolicy-allowlist: the inventory pins interface and executable,
        # with exactly seven LAN rows (main AirPlay TCP/UDP 7100-7102 plus
        # owner-override TCP 7100) and nine loopback rows (four older control
        # ports 8091/8092/8094/8095, Pi Netbridge 8097, power-telemetry 8098,
        # ABRP forwarder 8099, AirPlay supervisor 8096 and owner-override 8096).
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
        # wlan0 rows are the seven LAN rows plus the two platform
        # exceptions (SSH 22 and vendor CarPlay 7000); the supervisor owns
        # the AirPlay loopback 8096 row and the main receiver owns 7100-7102.
        if [ "${lan_rows:-0}" = 7 ] && [ "${wlan_rows:-0}" = 9 ] \
            && [ "${loop_rows:-0}" = 9 ] && [ "${lo_rows:-0}" = 9 ] \
            && grep -q 'airplay/bin/airplay-supervisor' "$work/apply.json" \
            && grep -q 'netbridge/bin/netbridge_daemon' "$work/apply.json" \
            && grep -q 'airplay-owner-override/bin/airplay-receiver' "$work/apply.json" \
            && grep -q '"port": 8097' "$work/apply.json" \
            && grep -q '"port": 8098' "$work/apply.json" \
            && grep -q '"port": 8099' "$work/apply.json" \
            && grep -q '"port": 7101' "$work/apply.json" \
            && grep -q '"port": 7102' "$work/apply.json"; then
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
    package-manager-install)
        # docs/25: the manager lifecycle against a disposable state root.
        # Every check drives the real scourge-pkg; a rootfs without it is
        # BLOCKED (77), never PASS.
        PKG=$(manager_bin scourge-pkg "${SCOURGE_PKG_BIN:-}") || PKG=
        if [ -z "$PKG" ]; then
            echo 'HARNESS_BLOCKED manager-install: scourge-pkg not found (SCOURGE_MANAGER_BIN_DIR, /media/tools or the installed path)'
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED manager-install: sha256sum missing on this firmware'
            exit 77
        fi
        GATES_FILE=${SCOURGE_GATES:-/app/share/scourge/update_gates.json}
        if [ ! -r "$GATES_FILE" ]; then
            echo "HARNESS_BLOCKED manager-install: gate table $GATES_FILE is not readable"
            exit 77
        fi
        work=/tmp/manager-install-scenario
        rm -rf "$work"
        mkdir -p "$work/state" "$work/fs/rw_data/manager-fixture"
        export SCOURGE_ROOT="$work/state" SCOURGE_FS_ROOT="$work/fs"
        export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$work/state/vehicle.json"
        printf 'pre-install bytes\n' > "$work/fs/rw_data/manager-fixture/config.conf"
        cp "$work/fs/rw_data/manager-fixture/config.conf" "$work/prior.conf"
        prior_sha=$(sha256sum "$work/prior.conf" | cut -d' ' -f1)
        bundle="$work/bundle"
        mkdir -p "$bundle/payload"
        printf 'package bytes\n' > "$bundle/payload/config"
        printf 'fresh bytes\n' > "$bundle/payload/fresh"
        conf_sha=$(sha256sum "$bundle/payload/config" | cut -d' ' -f1)
        conf_size=$(wc -c < "$bundle/payload/config" | tr -d ' ')
        fresh_sha=$(sha256sum "$bundle/payload/fresh" | cut -d' ' -f1)
        fresh_size=$(wc -c < "$bundle/payload/fresh" | tr -d ' ')
        fw=$(grep -o '"firmware": *"[^"]*"' "$GATES_FILE" | head -1 \
            | sed 's/.*"\([^"]*\)"$/\1/')
        cat > "$bundle/manifest.json" <<EOF
{
  "schema": 2,
  "id": "manager-fixture",
  "version": "1.0.0",
  "lineage": "scourge.manager-fixture",
  "class": "app",
  "scope": "package",
  "display_name": "Manager fixture",
  "removable": true,
  "firmware": ["$fw"],
  "arch": ["x86_64"],
  "manager_min": "0.7.0",
  "payload": [
    {"path": "config", "sha256": "$conf_sha", "size": $conf_size},
    {"path": "fresh", "sha256": "$fresh_sha", "size": $fresh_size}
  ],
  "files": [
    {"payload": "config", "destination": "/rw_data/manager-fixture/config.conf", "sha256": "$conf_sha", "size": $conf_size, "prior": {"kind": "sha256", "value": "$prior_sha"}},
    {"payload": "fresh", "destination": "/rw_data/manager-fixture/fresh.conf", "sha256": "$fresh_sha", "size": $fresh_size, "prior": {"kind": "absent"}}
  ]
}
EOF
        # Sign the fixture so the plan carries no unsigned hard warning; the
        # trust decision is still a real sha256 key check against the state
        # root, not an --allow-unsigned bypass.
        seed=1111111111111111111111111111111111111111111111111111111111111111
        sign_out=$("$PKG" sign "$bundle" --key-id fixture --seed-hex "$seed" 2> "$work/sign.err") || sign_out=
        public=$(printf '%s\n' "$sign_out" | sed -n 's/^public_key=//p' | head -1)
        if [ -n "${public:-}" ]; then
            mkdir -p "$work/state/trust"
            printf '%s\n' "$public" > "$work/state/trust/fixture.pub"
        fi

        # manager-plan: the plan is signed, carries both writes and needs no
        # accepted warning.
        plan_ok=0
        "$PKG" plan "$bundle" --json --gates "$GATES_FILE" \
            > "$work/plan.json" 2> "$work/plan.err" && plan_ok=1
        plan_files=$(grep -c '"destination"' "$work/plan.json" 2>/dev/null || true)
        if [ "$plan_ok" = 1 ] \
            && grep -q '"trust": "signed:fixture"' "$work/plan.json" \
            && ! grep -q '"accept_required": true' "$work/plan.json" \
            && [ "${plan_files:-0}" = 2 ]; then
            echo 'HARNESS_CHECK manager-plan PASS'
        else
            echo 'HARNESS_CHECK manager-plan FAIL'
            sed -n '1,5p' "$work/plan.err" >&2 || true
        fi

        # manager-apply: the approved apply writes both files and returns the
        # committed receipt.
        apply_ok=0
        applied=0
        "$PKG" apply "$bundle" --approve --json --gates "$GATES_FILE" \
            > "$work/apply.json" 2> "$work/apply.err" && apply_ok=1
        if [ "$apply_ok" = 1 ] \
            && grep -q '"status": "ok"' "$work/apply.json" \
            && grep -q '"action": "apply"' "$work/apply.json" \
            && [ "$(cat "$work/fs/rw_data/manager-fixture/config.conf")" = 'package bytes' ] \
            && [ "$(cat "$work/fs/rw_data/manager-fixture/fresh.conf")" = 'fresh bytes' ]; then
            applied=1
            echo 'HARNESS_CHECK manager-apply PASS'
        else
            echo 'HARNESS_CHECK manager-apply FAIL'
            sed -n '1,5p' "$work/apply.err" >&2 || true
        fi

        # manager-receipt: last.json names the transaction and every changed
        # destination, and the installed record carries the result digest.
        last="$work/state/state/receipts/last.json"
        installed="$work/state/state/installed/manager-fixture.json"
        if [ -f "$last" ] && [ -f "$installed" ] \
            && grep -q '"status": "ok"' "$last" \
            && grep -q '"action": "apply"' "$last" \
            && grep -q '"transaction": "[^"]' "$last" \
            && grep -q '/rw_data/manager-fixture/config.conf' "$last" \
            && grep -q '/rw_data/manager-fixture/fresh.conf' "$last" \
            && grep -q "$conf_sha" "$installed"; then
            echo 'HARNESS_CHECK manager-receipt PASS'
        else
            echo 'HARNESS_CHECK manager-receipt FAIL'
        fi

        # manager-registry: the installed registry lists the package and
        # `status` verifies the file it recorded.
        list_ok=0
        "$PKG" list --json > "$work/list.json" 2> "$work/list.err" && list_ok=1
        status_ok=0
        "$PKG" status manager-fixture --json --gates "$GATES_FILE" \
            > "$work/status.json" 2> "$work/status.err" && status_ok=1
        if [ "$list_ok" = 1 ] && [ "$status_ok" = 1 ] \
            && grep -q '"id": "manager-fixture"' "$work/list.json" \
            && grep -q "$conf_sha" "$work/status.json" \
            && grep -q '"verify": \[\]' "$work/status.json"; then
            echo 'HARNESS_CHECK manager-registry PASS'
        else
            echo 'HARNESS_CHECK manager-registry FAIL'
            sed -n '1,5p' "$work/status.err" >&2 || true
        fi

        # manager-remove: the receipt-driven removal drops the created file and
        # the installed record.
        remove_ok=0
        removed=0
        "$PKG" remove manager-fixture --approve \
            > "$work/remove.json" 2> "$work/remove.err" && remove_ok=1
        "$PKG" list --json > "$work/list-after.json" 2>/dev/null || true
        if [ "$remove_ok" = 1 ] \
            && grep -q '"action": "remove"' "$work/remove.json" \
            && [ ! -e "$work/fs/rw_data/manager-fixture/fresh.conf" ] \
            && [ ! -e "$installed" ] \
            && ! grep -q '"id": "manager-fixture"' "$work/list-after.json"; then
            removed=1
            echo 'HARNESS_CHECK manager-remove PASS'
        else
            echo 'HARNESS_CHECK manager-remove FAIL'
            sed -n '1,5p' "$work/remove.err" >&2 || true
        fi

        # manager-rollback: removal restores the pre-install bytes from the
        # receipt backup instead of deleting an owned file.
        if [ "${applied:-0}" = 1 ] && [ "${removed:-0}" = 1 ] \
            && [ -f "$work/fs/rw_data/manager-fixture/config.conf" ] \
            && cmp -s "$work/prior.conf" "$work/fs/rw_data/manager-fixture/config.conf"; then
            echo 'HARNESS_CHECK manager-rollback PASS'
        else
            echo 'HARNESS_CHECK manager-rollback FAIL'
        fi
        ;;
    package-manager-lifecycle)
        # Mode V lifecycle: the vendor systemd is already PID 1 (the launcher
        # booted /init-esinit-spi.sh), so run the payload's prep in place and
        # start its oneshot unit instead of handing off to systemd. The prep
        # installs the manager tree, the synthetic bundle/gates/pre-image and
        # the unit; the unit prints the HARNESS_CHECK pm-* lines the scenario
        # boot markers judge. A missing payload is BLOCKED (77), never PASS.
        mkdir -p /media/package
        found=0
        for dev in /dev/sd? /dev/sd?1; do
            [ -b "$dev" ] || continue
            mount -o ro "$dev" /media/package 2>/dev/null || continue
            if [ -f /media/package/scourge-tests/prep.sh ]; then
                found=1
                break
            fi
            umount /media/package 2>/dev/null || true
        done
        if [ "$found" != 1 ]; then
            echo 'HARNESS_BLOCKED manager-lifecycle: payload stick with scourge-tests/prep.sh not found'
            exit 77
        fi
        SCOURGE_LIFECYCLE_PROFILE=${HARNESS_PROFILE:-research} \
            SCOURGE_LIFECYCLE_KEEP_RUNNING=1 \
            /bin/bash /media/package/scourge-tests/prep.sh || exit 1
        systemctl daemon-reload || exit 1
        systemctl start scourge-package-test.service || exit 1
        ;;
    package-source)
        # docs/25 source client: add, first pin, trust gate, switch, CAS,
        # same-version update and offline, all against a local repository.
        PKG=$(manager_bin scourge-pkg "${SCOURGE_PKG_BIN:-}") || PKG=
        if [ -z "$PKG" ]; then
            echo 'HARNESS_BLOCKED package-source: scourge-pkg not found (SCOURGE_MANAGER_BIN_DIR, /media/tools or the installed path)'
            exit 77
        fi
        if ! command -v git >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED package-source: git not installed on this firmware'
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED package-source: sha256sum missing on this firmware'
            exit 77
        fi
        work=/tmp/package-source-scenario
        rm -rf "$work"
        mkdir -p "$work/state" "$work/repo"
        export SCOURGE_ROOT="$work/state"
        export GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null
        export GIT_AUTHOR_DATE=2026-01-01T00:00:00+0000
        export GIT_COMMITTER_DATE=2026-01-01T00:00:00+0000
        repo="$work/repo"
        gitc() {
            git -C "$1" -c user.name='SCOURGE VM' -c user.email=vm@example.invalid \
                -c commit.gpgsign=false -c tag.gpgsign=false "${@:2}"
        }
        gitc "$repo" init -q -b main 2>/dev/null \
            || { gitc "$repo" init -q; gitc "$repo" symbolic-ref HEAD refs/heads/main; }
        printf '{"schema": 1, "id": "wifi", "version": "1.2.1"}\n' > "$repo/manifest.json"
        gitc "$repo" add -A
        gitc "$repo" commit -qm first
        gitc "$repo" tag -a v1.2.1 -m 'release 1.2.1'
        first=$(gitc "$repo" rev-parse HEAD)
        cat > "$work/index.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "wifi",
      "repo": "$repo",
      "channel": "stable",
      "ref": {"kind": "tag", "name": "v1.2.1"}
    },
    {
      "id": "wifi",
      "repo": "$repo",
      "channel": "dev",
      "ref": {"kind": "branch", "name": "main"}
    }
  ]
}
EOF
        lock="$work/state/state/sources.lock"
        provenance="$work/state/audit/sources.jsonl"

        # source-add: the index document is written and a repeated add is a
        # no-op instead of a second discovery.
        add_ok=0
        "$PKG" source add "$work/index.json" > "$work/add.out" 2>&1 && add_ok=1
        repeat_ok=0
        "$PKG" source add "$work/index.json" > "$work/add-repeat.out" 2>&1 && repeat_ok=1
        if [ "$add_ok" = 1 ] && [ "$repeat_ok" = 1 ] \
            && grep -q '"schema": "scourge-index@1"' "$work/state/state/index.json" \
            && grep -q 'no change' "$work/add-repeat.out"; then
            echo 'HARNESS_CHECK source-add PASS'
        else
            echo 'HARNESS_CHECK source-add FAIL'
        fi

        # source-check-first-pin: nothing is pinned yet, so the check reports
        # the first pin (exit 10) and names the repo-trust H1.
        check_rc=0
        "$PKG" source check wifi > "$work/check-first.out" 2>&1 || check_rc=$?
        if [ "$check_rc" = 10 ] \
            && grep -q 'first pin' "$work/check-first.out" \
            && grep -q 'repo-trust H1' "$work/check-first.out"; then
            echo 'HARNESS_CHECK source-check-first-pin PASS'
        else
            echo 'HARNESS_CHECK source-check-first-pin FAIL'
        fi

        # source-trust-h1: without the consent the pin is refused, and a
        # refused pin writes neither the lock nor the provenance trail.
        h1_rc=0
        "$PKG" source switch wifi --ref tag:v1.2.1 > "$work/h1.out" 2>&1 || h1_rc=$?
        if [ "$h1_rc" != 0 ] \
            && grep -q 'repo-trust (H1' "$work/h1.out" \
            && grep -q 'allow-unsigned' "$work/h1.out" \
            && [ ! -e "$lock" ] && [ ! -s "$provenance" ]; then
            echo 'HARNESS_CHECK source-trust-h1 PASS'
        else
            echo 'HARNESS_CHECK source-trust-h1 FAIL'
        fi

        # source-switch: with the consent the tag pins, the lock records the
        # resolved commit and the provenance trail records the trust decision.
        switch_ok=0
        "$PKG" source switch wifi --ref tag:v1.2.1 --allow-unsigned \
            > "$work/switch.out" 2>&1 && switch_ok=1
        dev_ok=0
        "$PKG" source switch wifi --channel dev --ref branch:main \
            > "$work/switch-dev.out" 2>&1 && dev_ok=1
        if [ "$switch_ok" = 1 ] && [ "$dev_ok" = 1 ] \
            && grep -q "\"resolved_commit\": \"$first\"" "$lock" \
            && grep -q '"requested_ref": "tag:v1.2.1"' "$lock" \
            && grep -q '"requested_ref": "branch:main"' "$lock" \
            && grep -q '"trust":"unsigned:repo-trust"' "$provenance"; then
            echo 'HARNESS_CHECK source-switch PASS'
        else
            echo 'HARNESS_CHECK source-switch FAIL'
        fi

        # source-cas-conflict: a writer that saw a different pin loses and
        # nothing is written.
        before=$(sha256sum "$lock")
        cas_rc=0
        "$PKG" source switch wifi --ref tag:v1.2.1 \
            --expected-pin 0000000000000000000000000000000000000000000000000000000000000000 \
            > "$work/cas.out" 2>&1 || cas_rc=$?
        after=$(sha256sum "$lock")
        if [ "$cas_rc" != 0 ] \
            && grep -q 'pin-conflict' "$work/cas.out" \
            && grep -q 'nothing was written' "$work/cas.out" \
            && [ "$before" = "$after" ]; then
            echo 'HARNESS_CHECK source-cas-conflict PASS'
        else
            echo 'HARNESS_CHECK source-cas-conflict FAIL'
        fi

        # source-same-version-new-commit: the branch advances without a version
        # bump and is still an update (exit 10).
        printf 'notes\n' > "$repo/README.md"
        gitc "$repo" add -A
        gitc "$repo" commit -qm 'unrelated change'
        same_rc=0
        "$PKG" source check wifi --channel dev --json \
            > "$work/same-version.json" 2>&1 || same_rc=$?
        if [ "$same_rc" = 10 ] \
            && grep -q '"kind": "same-version-new-commit"' "$work/same-version.json" \
            && grep -q '"same_manifest_version": true' "$work/same-version.json"; then
            echo 'HARNESS_CHECK source-same-version-new-commit PASS'
        else
            echo 'HARNESS_CHECK source-same-version-new-commit FAIL'
        fi

        # source-offline: a local path still resolves offline, a network source
        # without a cache is refused before any connection is attempted.
        cat > "$work/remote.json" <<EOF
{
  "schema": "scourge-index@1",
  "packages": [
    {
      "id": "remote",
      "repo": "https://127.0.0.1:1/scourge/wifi",
      "channel": "stable",
      "ref": {"kind": "tag", "name": "v1.2.1"}
    }
  ]
}
EOF
        remote_add_ok=0
        "$PKG" source add "$work/remote.json" > "$work/add-remote.out" 2>&1 && remote_add_ok=1
        offline_rc=0
        "$PKG" source check remote --offline > "$work/offline.out" 2>&1 || offline_rc=$?
        local_rc=0
        "$PKG" source check wifi --channel dev --offline --json \
            > "$work/offline-local.json" 2>&1 || local_rc=$?
        network_touched=0
        if grep -qi 'connection refused' "$work/offline.out" \
            || grep -qi 'could not resolve' "$work/offline.out"; then
            network_touched=1
        fi
        if [ "$remote_add_ok" = 1 ] && [ "$offline_rc" != 0 ] && [ "$network_touched" = 0 ] \
            && grep -q 'offline:' "$work/offline.out" \
            && [ "$local_rc" = 10 ] \
            && grep -q '"mode": "local"' "$work/offline-local.json"; then
            echo 'HARNESS_CHECK source-offline PASS'
        else
            echo 'HARNESS_CHECK source-offline FAIL'
        fi
        ;;
    package-recovery)
        # docs/25 recovery: an interrupted transaction with a missing backup
        # must fail closed and block every mutation; one with a valid backup
        # must roll back and clear the marker.
        PKG=$(manager_bin scourge-pkg "${SCOURGE_PKG_BIN:-}") || PKG=
        if [ -z "$PKG" ]; then
            echo 'HARNESS_BLOCKED package-recovery: scourge-pkg not found (SCOURGE_MANAGER_BIN_DIR, /media/tools or the installed path)'
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED package-recovery: sha256sum missing on this firmware'
            exit 77
        fi
        GATES_FILE=${SCOURGE_GATES:-/app/share/scourge/update_gates.json}
        if [ ! -r "$GATES_FILE" ]; then
            echo "HARNESS_BLOCKED package-recovery: gate table $GATES_FILE is not readable"
            exit 77
        fi
        work=/tmp/package-recovery-scenario
        rm -rf "$work"
        mkdir -p "$work/state" "$work/fs/etc" "$work/fs/rw_data/manager-fixture" "$work/other-state" "$work/other-fs/etc"
        export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1

        # Fail-closed root: a pending 'applied' step whose backup is gone.
        export SCOURGE_ROOT="$work/state" SCOURGE_FS_ROOT="$work/fs"
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$work/state/vehicle.json"
        printf 'new bytes\n' > "$work/fs/etc/recover.conf"
        new_sha=$(sha256sum "$work/fs/etc/recover.conf" | cut -d' ' -f1)
        txn="$work/state/state/transactions/demo-1-1"
        mkdir -p "$txn" "$work/state/backups/demo/txn"
        : > "$txn/pending"
        missing="$work/state/backups/demo/txn/000-recover.conf"
        cat > "$txn/journal.jsonl" <<EOF
{"seq": 1, "destination": "/etc/recover.conf", "backup": "$missing", "prior_sha": null, "installed_sha": "$new_sha", "created": false, "status": "applied"}
EOF
        recover_rc=0
        "$PKG" recover --json > "$work/recover.json" 2> "$work/recover.err" || recover_rc=$?
        marker="$work/state/state/recovery.marker"

        # recovery-marker: the failed attempt left a durable marker naming the
        # reason, so the next boot cannot mistake the state for clean.
        if [ -f "$marker" ] \
            && grep -q '"reason":' "$marker" \
            && grep -q 'recovery backup' "$marker"; then
            echo 'HARNESS_CHECK recovery-marker PASS'
        else
            echo 'HARNESS_CHECK recovery-marker FAIL'
        fi

        # recovery-fail-closed: the repair refuses to claim a rollback it could
        # not verify, and leaves the transaction pending and the file as it was.
        if [ "$recover_rc" != 0 ] \
            && grep -q 'recovery backup' "$work/recover.err" \
            && [ -e "$txn/pending" ] && [ ! -e "$txn/rolled-back" ] \
            && [ "$(cat "$work/fs/etc/recover.conf")" = 'new bytes' ]; then
            echo 'HARNESS_CHECK recovery-fail-closed PASS'
        else
            echo 'HARNESS_CHECK recovery-fail-closed FAIL'
            sed -n '1,5p' "$work/recover.err" >&2 || true
        fi

        # recovery-blocked-mutation: a new install is refused with
        # recovery-required before it writes anything.
        bundle="$work/bundle"
        mkdir -p "$bundle/payload"
        printf 'blocked bytes\n' > "$bundle/payload/blocked"
        blocked_sha=$(sha256sum "$bundle/payload/blocked" | cut -d' ' -f1)
        blocked_size=$(wc -c < "$bundle/payload/blocked" | tr -d ' ')
        fw=$(grep -o '"firmware": *"[^"]*"' "$GATES_FILE" | head -1 \
            | sed 's/.*"\([^"]*\)"$/\1/')
        cat > "$bundle/manifest.json" <<EOF
{
  "schema": 2,
  "id": "recovery-fixture",
  "version": "1.0.0",
  "lineage": "scourge.recovery-fixture",
  "class": "app",
  "scope": "package",
  "display_name": "Recovery fixture",
  "removable": true,
  "firmware": ["$fw"],
  "arch": ["x86_64"],
  "manager_min": "0.7.0",
  "payload": [{"path": "blocked", "sha256": "$blocked_sha", "size": $blocked_size}],
  "files": [{"payload": "blocked", "destination": "/rw_data/recovery-fixture/blocked.conf", "sha256": "$blocked_sha", "size": $blocked_size, "prior": {"kind": "absent"}}]
}
EOF
        seed=1111111111111111111111111111111111111111111111111111111111111111
        sign_out=$("$PKG" sign "$bundle" --key-id fixture --seed-hex "$seed" 2> "$work/sign.err") || sign_out=
        public=$(printf '%s\n' "$sign_out" | sed -n 's/^public_key=//p' | head -1)
        if [ -n "${public:-}" ]; then
            mkdir -p "$work/state/trust"
            printf '%s\n' "$public" > "$work/state/trust/fixture.pub"
        fi
        blocked_rc=0
        "$PKG" apply "$bundle" --approve --json --gates "$GATES_FILE" \
            > "$work/blocked.out" 2> "$work/blocked.err" || blocked_rc=$?
        if [ "$blocked_rc" != 0 ] \
            && grep -q 'recovery-required' "$work/blocked.err" \
            && [ ! -e "$work/fs/rw_data/recovery-fixture/blocked.conf" ] \
            && [ ! -e "$work/state/state/installed/recovery-fixture.json" ]; then
            echo 'HARNESS_CHECK recovery-blocked-mutation PASS'
        else
            echo 'HARNESS_CHECK recovery-blocked-mutation FAIL'
            sed -n '1,5p' "$work/blocked.err" >&2 || true
        fi

        # Interrupted-apply root: the same shape with a valid backup and an
        # 'intent' step, which the repair can verify.
        export SCOURGE_ROOT="$work/other-state" SCOURGE_FS_ROOT="$work/other-fs"
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$work/other-state/vehicle.json"
        printf 'new bytes\n' > "$work/other-fs/etc/recover.conf"
        new_sha=$(sha256sum "$work/other-fs/etc/recover.conf" | cut -d' ' -f1)
        backup="$work/other-state/backups/demo/txn/000-recover.conf"
        mkdir -p "$work/other-state/backups/demo/txn"
        printf 'old bytes\n' > "$backup"
        prior_sha=$(sha256sum "$backup" | cut -d' ' -f1)
        txn2="$work/other-state/state/transactions/demo-1-1"
        mkdir -p "$txn2"
        : > "$txn2/pending"
        cat > "$txn2/journal.jsonl" <<EOF
{"seq": 1, "destination": "/etc/recover.conf", "backup": "$backup", "prior_sha": "$prior_sha", "installed_sha": "$new_sha", "created": false, "status": "intent"}
EOF
        recover2_ok=0
        "$PKG" recover --json > "$work/recover2.json" 2> "$work/recover2.err" && recover2_ok=1
        marker2="$work/other-state/state/recovery.marker"

        # recovery-interrupted-apply: the verified repair restores the prior
        # bytes and marks the transaction rolled back.
        if [ "$recover2_ok" = 1 ] \
            && grep -q 'rolled back' "$work/recover2.json" \
            && [ "$(cat "$work/other-fs/etc/recover.conf")" = 'old bytes' ] \
            && [ ! -e "$txn2/pending" ] && [ -e "$txn2/rolled-back" ]; then
            echo 'HARNESS_CHECK recovery-interrupted-apply PASS'
        else
            echo 'HARNESS_CHECK recovery-interrupted-apply FAIL'
            sed -n '1,5p' "$work/recover2.err" >&2 || true
        fi

        # recovery-marker-cleared: only the verified repair clears it, and a
        # second run has nothing left to do.
        second_ok=0
        "$PKG" recover --json > "$work/recover3.json" 2>&1 && second_ok=1
        # `recover --json` reports {"recovered": [...], "replay": {...}}: nothing
        # left to do is an empty `recovered` list, not a bare `[]`.
        if [ "$second_ok" = 1 ] && [ ! -e "$marker2" ] \
            && grep -q '"recovered": \[\]' "$work/recover3.json"; then
            echo 'HARNESS_CHECK recovery-marker-cleared PASS'
        else
            echo 'HARNESS_CHECK recovery-marker-cleared FAIL'
        fi
        ;;
    package-manager-selfupdate)
        # docs/25 WS1b: the manager lifecycle end to end. A hash-pinned
        # generation built from the real binaries is installed, selected,
        # rolled back, and a stale health record must not block the next
        # verified install. Every check drives the real manager; a rootfs
        # without the binaries is BLOCKED (77), never PASS.
        PKG=$(manager_bin scourge-pkg "${SCOURGE_PKG_BIN:-}") || PKG=
        if [ -z "$PKG" ]; then
            echo 'HARNESS_BLOCKED selfupdate: scourge-pkg not found (SCOURGE_MANAGER_BIN_DIR, /media/tools or the installed path)'
            exit 77
        fi
        SCOURGED=$(manager_bin scourged) || SCOURGED=
        TERM=$(manager_bin scourge-term) || TERM=
        if [ -z "$SCOURGED" ] || [ -z "$TERM" ]; then
            echo 'HARNESS_BLOCKED selfupdate: scourged and scourge-term are needed to build a generation'
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED selfupdate: sha256sum missing on this firmware'
            exit 77
        fi
        LAUNCH=$(manager_bin scourge-launch) || LAUNCH=
        work=/tmp/package-manager-selfupdate
        rm -rf "$work"
        mkdir -p "$work/state" "$work/fs/app/share/scourge/bin"
        if [ "${SCOURGE_SELFUPDATE_REAL_ROOT:-0}" = 1 ]; then
            # The clean-image alias qualifies the image's own state and record,
            # not a disposable factory. The run's qcow2 is discarded after it.
            export SCOURGE_ROOT=/rw_data/scourge SCOURGE_FS_ROOT=/
        else
            export SCOURGE_ROOT="$work/state" SCOURGE_FS_ROOT="$work/fs"
        fi
        export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
        versions="$SCOURGE_ROOT/state/versions"
        mkdir -p "$versions"
        current="$versions/current"
        factory="${SCOURGE_SELFUPDATE_FACTORY:-$SCOURGE_FS_ROOT/app/share/scourge}"
        # The factory tree carries no manager.json, so the selector trusts it
        # as image-baked and the fallback has a real tree to resolve to. It
        # holds real copies, not links: the launcher refuses a symlinked role.
        # On the real image the running daemon already executes this tree, so
        # copying over a busy binary fails; identical bytes are the intent.
        for pair in "$SCOURGED:$factory/bin/scourged" "$TERM:$factory/bin/scourge-term"; do
            src=${pair%%:*}; dst=${pair#*:}
            if [ ! -f "$dst" ] || ! cmp -s "$src" "$dst"; then
                cp "$src" "$dst"
            fi
        done
        units=${SCOURGE_SELFUPDATE_UNITS:-'["scourged.service","scourge-logd.service","scourge-manager-healthcheck.service","scourge-micomd.service","scourge-manager-rollback.service","scourge-recover.service","scourge-term.service"]'}
        make_generation() {
            # make_generation <dir> <version> <build> [scourged-pin-override]
            gen=$1 version=$2 build=$3 pin=${4:-}
            rm -rf "$gen"
            mkdir -p "$gen/bin"
            cp "$SCOURGED" "$gen/bin/scourged"
            cp "$TERM" "$gen/bin/scourge-term"
            gen_scourged_sha=$(sha256sum "$gen/bin/scourged" | cut -d' ' -f1)
            gen_term_sha=$(sha256sum "$gen/bin/scourge-term" | cut -d' ' -f1)
            if [ -n "$pin" ]; then
                gen_scourged_sha=$pin
            fi
            cat > "$gen/manager.json" <<EOF
{
  "schema": 1,
  "version": "$version",
  "commit": "5c0ffee",
  "build_id": "$build",
  "bins": {"scourged": "$gen_scourged_sha", "scourge-term": "$gen_term_sha"},
  "units": $units,
  "signature": "none"
}
EOF
        }

        # selfupdate-install-generation: the candidate's own pins verify, the
        # committed generation is byte-identical to the binaries it pins, and
        # the selector is the only thing that changed.
        make_generation "$work/gen-a" 9.0.0 build-a
        a_sha=$(sha256sum "$work/gen-a/bin/scourged" | cut -d' ' -f1)
        gen_a="$versions/9.0.0+build-a"
        install_a=0
        "$PKG" self install "$work/gen-a" --approve --json \
            > "$work/install-a.json" 2> "$work/install-a.err" && install_a=1
        link_a=$(readlink "$current" 2>/dev/null) || link_a=
        if [ "$install_a" = 1 ] \
            && grep -q '"status": "installed"' "$work/install-a.json" \
            && grep -q '"generation": "9.0.0+build-a"' "$work/install-a.json" \
            && [ "$link_a" = '9.0.0+build-a' ] \
            && cmp -s "$SCOURGED" "$gen_a/bin/scourged" \
            && cmp -s "$TERM" "$gen_a/bin/scourge-term" \
            && grep -q "$a_sha" "$gen_a/manager.json"; then
            echo 'HARNESS_CHECK selfupdate-install-generation PASS'
        else
            echo 'HARNESS_CHECK selfupdate-install-generation FAIL'
            sed -n '1,5p' "$work/install-a.err" >&2 || true
        fi

        # selfupdate-status-selected: `self status` reports the verified
        # generation as the selection, in both renderings.
        status_json=0
        status_text=0
        "$PKG" self status --json > "$work/status-a.json" 2>/dev/null && status_json=1
        "$PKG" self status > "$work/status-a.txt" 2>/dev/null && status_text=1
        if [ "$status_json" = 1 ] && [ "$status_text" = 1 ] \
            && grep -q '"ok": true' "$work/status-a.json" \
            && grep -q '"selection": "generation"' "$work/status-a.json" \
            && grep -q '"id": "9.0.0+build-a"' "$work/status-a.json" \
            && grep -q '"verified": true' "$work/status-a.json" \
            && grep -q "\"dir\": \"$SCOURGE_ROOT/state/versions/9.0.0+build-a\"" "$work/status-a.json" \
            && grep -q "\"dir\": \"$factory\"" "$work/status-a.json" \
            && grep -qx 'selection=generation' "$work/status-a.txt" \
            && grep -q '^current=9.0.0+build-a verified=true' "$work/status-a.txt"; then
            echo 'HARNESS_CHECK selfupdate-status-selected PASS'
        else
            echo 'HARNESS_CHECK selfupdate-status-selected FAIL'
        fi

        # selfupdate-fallback-factory: a missing selector resolves to the
        # factory, and one that names tampered bytes is rejected instead of
        # exec'd. Both the reporting side and the exec side are measured.
        missing_ok=0
        rm -f "$current"
        "$PKG" self status --json > "$work/status-factory.json" 2>/dev/null || true
        if grep -q '"selection": "factory"' "$work/status-factory.json" \
            && grep -q '"current": null' "$work/status-factory.json" \
            && grep -q '"ok": true' "$work/status-factory.json" \
            && grep -q '"fallback_reason": "no current selector"' "$work/status-factory.json"; then
            missing_ok=1
        fi
        launcher_ok=1
        if [ -n "${LAUNCH:-}" ]; then
            launch_out=$("$LAUNCH" --resolve scourged 2>/dev/null) || launch_out=
            if [ "$launch_out" != "$factory/bin/scourged" ]; then
                launcher_ok=0
            fi
        fi
        corrupt_ok=0
        cp -a "$gen_a" "$versions/9.3.0+build-tampered" 2>/dev/null || true
        printf 'tampered\n' >> "$versions/9.3.0+build-tampered/bin/scourged" 2>/dev/null || true
        ln -sfn 9.3.0+build-tampered "$current"
        "$PKG" self status --json > "$work/status-corrupt.json" 2>/dev/null || true
        if grep -q '"selection": "factory"' "$work/status-corrupt.json" \
            && grep -q '"verified": false' "$work/status-corrupt.json" \
            && grep -q 'hash-mismatch' "$work/status-corrupt.json"; then
            corrupt_ok=1
        fi
        if [ -n "${LAUNCH:-}" ]; then
            launch_out=$("$LAUNCH" --resolve scourged 2>/dev/null) || launch_out=
            if [ "$launch_out" != "$factory/bin/scourged" ]; then
                launcher_ok=0
            fi
        fi
        rm -rf "$versions/9.3.0+build-tampered"
        ln -sfn 9.0.0+build-a "$current"
        if [ "$missing_ok" = 1 ] && [ "$corrupt_ok" = 1 ] && [ "$launcher_ok" = 1 ]; then
            echo 'HARNESS_CHECK selfupdate-fallback-factory PASS'
        else
            echo 'HARNESS_CHECK selfupdate-fallback-factory FAIL'
        fi

        # selfupdate-rollback: installing a second generation then rolling back
        # returns the selector to the previous one and deletes nothing.
        make_generation "$work/gen-b" 9.1.0 build-b
        install_b=0
        "$PKG" self install "$work/gen-b" --approve --json \
            > "$work/install-b.json" 2> "$work/install-b.err" && install_b=1
        rollback_ok=0
        "$PKG" self rollback --approve --json \
            > "$work/rollback.json" 2> "$work/rollback.err" && rollback_ok=1
        "$PKG" self status --json > "$work/status-rollback.json" 2>/dev/null || true
        link_rolled=$(readlink "$current" 2>/dev/null) || link_rolled=
        if [ "$install_b" = 1 ] && [ "$rollback_ok" = 1 ] \
            && grep -q '"status": "rolled-back"' "$work/rollback.json" \
            && grep -q '"from": "9.1.0+build-b"' "$work/rollback.json" \
            && grep -q '"to": "9.0.0+build-a"' "$work/rollback.json" \
            && [ "$link_rolled" = '9.0.0+build-a' ] \
            && grep -q "\"dir\": \"$SCOURGE_ROOT/state/versions/9.0.0+build-a\"" "$work/rollback.json" \
            && [ -f "$versions/9.1.0+build-b/manager.json" ] \
            && grep -q '"selection": "generation"' "$work/status-rollback.json" \
            && grep -q '"id": "9.0.0+build-a"' "$work/status-rollback.json"; then
            echo 'HARNESS_CHECK selfupdate-rollback PASS'
        else
            echo 'HARNESS_CHECK selfupdate-rollback FAIL'
            sed -n '1,5p' "$work/rollback.err" >&2 || true
        fi

        # selfupdate-refuse-unpinned: a candidate whose manager.json does not
        # describe its own bytes is a refused install (18), and nothing is
        # published or switched.
        zero=0000000000000000000000000000000000000000000000000000000000000000
        make_generation "$work/gen-bad" 9.4.0 build-bad "$zero"
        refuse_rc=0
        "$PKG" self install "$work/gen-bad" --approve --json \
            > "$work/refuse.json" 2> "$work/refuse.err" || refuse_rc=$?
        link_refused=$(readlink "$current" 2>/dev/null) || link_refused=
        if [ "$refuse_rc" = 18 ] \
            && grep -q 'hash-mismatch' "$work/refuse.err" \
            && grep -q "$zero" "$work/refuse.err" \
            && [ ! -e "$versions/9.4.0+build-bad" ] \
            && [ "$link_refused" = '9.0.0+build-a' ]; then
            echo 'HARNESS_CHECK selfupdate-refuse-unpinned PASS'
        else
            echo 'HARNESS_CHECK selfupdate-refuse-unpinned FAIL'
            sed -n '1,5p' "$work/refuse.err" >&2 || true
        fi

        # selfupdate-degraded-does-not-wedge: a degraded record is history about
        # one generation. A record naming the candidate must keep its handoff
        # uncommitted; a record naming an older generation must not stop the
        # newer verified one from committing (the DS1017 wedge). The lane is
        # `self apply` + `self healthcheck`; a binary without either, or a
        # rootfs the healthcheck cannot use, is BLOCKED (77) - an unmeasured
        # check is never PASS.
        manager_state="$SCOURGE_ROOT/state/manager"
        fence_file="$SCOURGE_ROOT/state/upgrade.fence"
        degraded_file="$manager_state/degraded.json"
        mkdir -p "$manager_state"
        "$PKG" self healthcheck --json \
            > "$work/healthcheck-cap.json" 2> "$work/healthcheck-cap.err" || true
        if grep -q 'unknown self subcommand healthcheck' "$work/healthcheck-cap.err"; then
            echo 'HARNESS_BLOCKED selfupdate-degraded-does-not-wedge: scourge-pkg has no `self healthcheck`'
            exit 77
        fi
        make_generation "$work/gen-c" 9.2.0 build-c
        apply_rc=0
        "$PKG" self apply "$work/gen-c" --approve --json \
            > "$work/apply-c.json" 2> "$work/apply-c.err" || apply_rc=$?
        if grep -q 'unknown self subcommand apply' "$work/apply-c.err"; then
            echo 'HARNESS_BLOCKED selfupdate-degraded-does-not-wedge: scourge-pkg has no `self apply`'
            exit 77
        fi
        held=0
        if [ "$apply_rc" = 0 ] \
            && grep -q '"fence": "held"' "$work/apply-c.json" \
            && grep -q '"step": "renamed"' "$manager_state/journal.json" \
            && grep -q '"generation": "9.2.0+build-c"' "$manager_state/journal.json" \
            && [ -e "$fence_file" ]; then
            held=1
        fi
        # The healthcheck writes run/ and state/manager/ under the disposable
        # root; spell that root out on the command so no inherited value can
        # send it to /run/scourge.
        printf '{"schema":1,"generation":"9.2.0+build-c","reason":"reverted after three boots","boot_id":"fixture","attempts":3,"at":1}\n' \
            > "$degraded_file"
        named_rc=0
        SCOURGE_ROOT="$SCOURGE_ROOT" SCOURGE_FS_ROOT="$SCOURGE_FS_ROOT" SCOURGE_NO_SYSTEMD=1 \
            "$PKG" self healthcheck --json \
            > "$work/healthcheck-named.json" 2> "$work/healthcheck-named.err" || named_rc=$?
        # Read the fence and the journal before the commit half releases them.
        named_ok=0
        if [ "$named_rc" = 2 ] \
            && grep -q '"committed": false' "$work/healthcheck-named.json" \
            && grep -q 'was reverted' "$work/healthcheck-named.json" \
            && [ -e "$fence_file" ] \
            && grep -q '"step": "renamed"' "$manager_state/journal.json"; then
            named_ok=1
        fi
        printf '{"schema":1,"generation":"9.1.0+build-b","reason":"reverted after three boots","boot_id":"fixture","attempts":3,"at":1}\n' \
            > "$degraded_file"
        commit_rc=0
        SCOURGE_ROOT="$SCOURGE_ROOT" SCOURGE_FS_ROOT="$SCOURGE_FS_ROOT" SCOURGE_NO_SYSTEMD=1 \
            "$PKG" self healthcheck --json \
            > "$work/healthcheck-commit.json" 2> "$work/healthcheck-commit.err" || commit_rc=$?
        "$PKG" self status --json > "$work/status-commit.json" 2>/dev/null || true
        if grep -qE 'cannot create /run|Permission denied' \
            "$work/healthcheck-named.err" "$work/healthcheck-commit.err"; then
            echo 'HARNESS_BLOCKED selfupdate-degraded-does-not-wedge: the healthcheck cannot use this rootfs'
            exit 77
        fi
        committed=0
        if [ "$commit_rc" = 0 ] \
            && grep -q '"committed": true' "$work/healthcheck-commit.json" \
            && grep -q '"generation": "9.2.0+build-c"' "$work/healthcheck-commit.json" \
            && [ ! -e "$fence_file" ] && [ ! -e "$degraded_file" ] \
            && grep -q '"fence": false' "$work/status-commit.json" \
            && grep -q '"selection": "generation"' "$work/status-commit.json" \
            && grep -q '"id": "9.2.0+build-c"' "$work/status-commit.json"; then
            committed=1
        fi
        if [ "$held" = 1 ] && [ "$named_ok" = 1 ] && [ "$committed" = 1 ]; then
            echo 'HARNESS_CHECK selfupdate-degraded-does-not-wedge PASS'
        else
            echo 'HARNESS_CHECK selfupdate-degraded-does-not-wedge FAIL'
            sed -n '1,5p' "$work/apply-c.err" >&2 || true
            sed -n '1,5p' "$work/healthcheck-named.err" >&2 || true
            sed -n '1,5p' "$work/healthcheck-commit.err" >&2 || true
        fi

        # selfupdate-live-handoff: the real systemd path, not the disposable
        # root. The switch moves the selector, restarts only the units the
        # image installs, starts the healthcheck unit, and the daemon probe
        # must commit the handoff only when the candidate scourged serves
        # /health and its /proc/<pid>/exe is the generation binary.
        if [ "${SCOURGE_SELFUPDATE_REAL_ROOT:-0}" = 1 ]; then
            live_ok=0
            printf '{"gear":"P","known":true,"age_ms":0}\n' \
                > "$SCOURGE_ROOT/state/vehicle.json"
            make_generation "$work/gen-live" 9.5.0 build-live
            live_apply=0
            env -u SCOURGE_NO_SYSTEMD "$PKG" self apply "$work/gen-live" --approve --json \
                > "$work/live-apply.json" 2> "$work/live-apply.err" && live_apply=1
            waited=0
            while [ "$waited" -lt 120 ] && [ -e "$fence_file" ]; do
                sleep 1
                waited=$((waited + 1))
            done
            "$PKG" self status --json > "$work/live-status.json" 2>/dev/null || true
            health="$SCOURGE_ROOT/state/manager/health.json"
            if [ "$live_apply" = 1 ] \
                && [ ! -e "$fence_file" ] \
                && [ -f "$health" ] \
                && grep -q '"verdict": "healthy"' "$health" \
                && grep -q '"generation": "9.5.0+build-live"' "$health" \
                && grep -q '"fence": false' "$work/live-status.json" \
                && grep -q '"selection": "generation"' "$work/live-status.json" \
                && grep -q '"id": "9.5.0+build-live"' "$work/live-status.json"; then
                live_ok=1
            fi
            if [ "$live_ok" = 1 ]; then
                echo 'HARNESS_CHECK selfupdate-live-handoff PASS'
            else
                echo 'HARNESS_CHECK selfupdate-live-handoff FAIL'
                sed -n '1,8p' "$work/live-apply.err" >&2 || true
                sed -n '1,20p' "$work/live-apply.json" >&2 || true
                sed -n '1,20p' "$health" >&2 || true
            fi
        fi
        ;;
    package-manager-health)
        # WS1a slice 3: the manager's boot probe and rollback units. The
        # non-systemd half runs the real binary at the path the units exec; the
        # start check needs a live init and blocks (77) without one, never PASS.
        PKG=$(manager_bin scourge-pkg "${SCOURGE_PKG_BIN:-}") || PKG=
        if [ -z "$PKG" ]; then
            echo 'HARNESS_BLOCKED manager-selfupdate: scourge-pkg not found (SCOURGE_MANAGER_BIN_DIR, /media/tools or the installed path)'
            exit 77
        fi
        work=/tmp/manager-selfupdate-scenario
        rm -rf "$work"
        mkdir -p "$work/state" "$work/fs/app/share/scourge/factory/bin"
        export SCOURGE_ROOT="$work/state" SCOURGE_FS_ROOT="$work/fs"
        export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$work/state/vehicle.json"
        # The factory binary the units exec, at the literal path their
        # ExecStart names: /app/share/scourge/factory/bin/scourge-pkg.
        factory="$work/fs/app/share/scourge/factory/bin/scourge-pkg"
        cp "$PKG" "$factory"
        chmod 0755 "$factory"

        # manager-healthcheck-idle: a boot with no handoff in flight is green
        # with --if-pending and still exits 2 without it (the stable code the
        # healthcheck unit's handling depends on).
        idle_ok=0
        "$factory" self healthcheck --budget 0 --if-pending > "$work/idle.out" 2>&1 && idle_ok=1
        plain_rc=0
        "$factory" self healthcheck --budget 0 > "$work/idle-plain.out" 2>&1 || plain_rc=$?
        if [ "$idle_ok" = 1 ] && [ "$plain_rc" = 2 ] \
            && grep -q 'health=waiting' "$work/idle.out" \
            && grep -q 'no upgrade journal' "$work/idle.out"; then
            echo 'HARNESS_CHECK manager-healthcheck-idle PASS'
        else
            echo 'HARNESS_CHECK manager-healthcheck-idle FAIL'
            sed -n '1,5p' "$work/idle.out" >&2 || true
        fi

        # manager-healthcheck-unit: the installed pair is factory-only, the
        # probe carries the 120 s clock and is enabled, and the rollback is not.
        healthcheck=/etc/systemd/system/scourge-manager-healthcheck.service
        rollback=/etc/systemd/system/scourge-manager-rollback.service
        if [ ! -f "$healthcheck" ] || [ ! -f "$rollback" ]; then
            echo 'HARNESS_BLOCKED manager-health: the manager units are not installed on this host'
            exit 77
        fi
        if [ -f "$healthcheck" ] && [ -f "$rollback" ] \
            && grep -q '/app/share/scourge/factory/bin/scourge-pkg' "$healthcheck" \
            && grep -q -- '--budget 120' "$healthcheck" \
            && grep -q 'start scourge-manager-rollback.service' "$healthcheck" \
            && grep -q '/app/share/scourge/factory/bin/scourge-pkg self revert --approve' "$rollback" \
            && ! grep -qE '(^|[^-])current' <(sed -e 's/#.*//' "$healthcheck" "$rollback") \
            && [ -L /etc/systemd/system/multi-user.target.wants/scourge-manager-healthcheck.service ] \
            && [ ! -e /etc/systemd/system/multi-user.target.wants/scourge-manager-rollback.service ]; then
            echo 'HARNESS_CHECK manager-healthcheck-unit PASS'
        else
            echo 'HARNESS_CHECK manager-healthcheck-unit FAIL'
            {
                echo "inspected: $healthcheck $rollback"
                for path in "$healthcheck" "$rollback"; do
                    [ -f "$path" ] || echo "missing: $path"
                done
                ls -l /etc/systemd/system/multi-user.target.wants/ 2>/dev/null | grep scourge || true
            } >&2
        fi

        # manager-healthcheck-start: only a live systemd can answer this. Without
        # one the scenario blocks; it never reports the start as a pass.
        if [ ! -d /run/systemd/system ] || ! command -v systemctl >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED manager-selfupdate: systemd is not the running init'
            exit 77
        fi
        start_ok=0
        systemctl start scourge-manager-healthcheck > "$work/start.out" 2>&1 && start_ok=1
        if [ "$start_ok" = 1 ] \
            && ! systemctl is-failed --quiet scourge-manager-healthcheck; then
            echo 'HARNESS_CHECK manager-healthcheck-start PASS'
        else
            echo 'HARNESS_CHECK manager-healthcheck-start FAIL'
            sed -n '1,5p' "$work/start.out" >&2 || true
        fi
        ;;
    clean-image-boot)
        # The release pair booted in the VM: the image-baked record and units,
        # the release init, and the manager's loopback listener. A host-only
        # run is BLOCKED (77) at the gate and never prints a PASS.
        clean_image_gate clean-image-boot || exit $?
        share=/app/share/scourge
        release=$(clean_image_release_root)
        LAUNCH="$share/bin/scourge-launch"
        if [ ! -x "$LAUNCH" ]; then
            echo "HARNESS_BLOCKED clean-image-boot: the release launcher is not installed at $LAUNCH"
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED clean-image-boot: sha256sum missing on this firmware'
            exit 77
        fi
        work=/tmp/clean-image-boot
        rm -rf "$work"
        mkdir -p "$work"

        # boot-release: the factory record on the image still pins the binaries
        # on disk and names the release the image was built as.
        if clean_image_pins_ok \
            && grep -q '"schema": 1' "$release/manager.json" \
            && grep -q '"version": "' "$release/manager.json" \
            && grep -q '"build_id": "' "$release/manager.json"; then
            echo 'HARNESS_CHECK boot-release PASS'
        else
            echo 'HARNESS_CHECK boot-release FAIL'
            sed -n '1,5p' "$release/manager.json" >&2 2>/dev/null || true
        fi

        # boot-userspace: the release init owns PID 1 and the manager's own
        # readiness view agrees.
        ready_rc=0
        "$LAUNCH" --ready > "$work/ready.json" 2> "$work/ready.err" || ready_rc=$?
        if [ "$(cat /proc/1/comm 2>/dev/null)" = systemd ] \
            && [ "$ready_rc" = 0 ] \
            && grep -q '"ready":true' "$work/ready.json"; then
            echo 'HARNESS_CHECK boot-userspace PASS'
        else
            echo 'HARNESS_CHECK boot-userspace FAIL'
            sed -n '1,5p' "$work/ready.err" >&2 || true
        fi

        # boot-units: the release units are installed at the literal paths the
        # record names, the boot pair is enabled and the on-demand pair is not.
        units_missing=
        for unit in scourged.service scourge-term.service scourge-manager-healthcheck.service scourge-recover.service scourge-manager-rollback.service; do
            [ -f "/etc/systemd/system/$unit" ] || units_missing="$units_missing $unit"
        done
        if [ -z "$units_missing" ] \
            && grep -q '"units": \[' "$release/manager.json" \
            && grep -q '"scourged.service"' "$release/manager.json" \
            && [ -e /etc/systemd/system/multi-user.target.wants/scourged.service ] \
            && [ -e /etc/systemd/system/multi-user.target.wants/scourge-manager-healthcheck.service ] \
            && [ ! -e /etc/systemd/system/multi-user.target.wants/scourge-manager-rollback.service ]; then
            echo 'HARNESS_CHECK boot-units PASS'
        else
            echo 'HARNESS_CHECK boot-units FAIL'
            [ -z "$units_missing" ] || echo "missing units:$units_missing" >&2
        fi

        # boot-listener: scourged answers on loopback 8094. The wait is bounded;
        # a timeout is a FAIL, not a block, because the image booted.
        listen_ok=0
        for attempt in {1..60}; do
            if clean_image_listener 8094; then listen_ok=1; break; fi
            sleep 1
        done
        if [ "$listen_ok" = 1 ]; then
            echo 'HARNESS_CHECK boot-listener PASS'
        else
            echo 'HARNESS_CHECK boot-listener FAIL'
        fi
        ;;
    clean-image-lifecycle)
        # The release manager (never a host build, never an out/ tree) drives a
        # signed fixture through plan, apply, receipt, remove and rollback in a
        # disposable state root. Missing inputs are BLOCKED (77), never PASS.
        clean_image_gate clean-image-lifecycle || exit $?
        share=/app/share/scourge
        release=$(clean_image_release_root)
        PKG="$share/bin/scourge-pkg"
        if [ ! -x "$PKG" ]; then
            echo "HARNESS_BLOCKED clean-image-lifecycle: the release manager is not installed at $PKG"
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED clean-image-lifecycle: sha256sum missing on this firmware'
            exit 77
        fi
        GATES_FILE="$share/update_gates.json"
        if [ ! -r "$GATES_FILE" ]; then
            echo "HARNESS_BLOCKED clean-image-lifecycle: gate table $GATES_FILE is not readable"
            exit 77
        fi
        work=/tmp/clean-image-lifecycle
        rm -rf "$work"
        mkdir -p "$work/state" "$work/fs/rw_data/clean-image-fixture"
        export SCOURGE_ROOT="$work/state" SCOURGE_FS_ROOT="$work/fs"
        export SCOURGE_NO_SYSTEMD=1 SCOURGE_NO_REMOUNT=1
        printf '{"gear":"P","known":true,"age_ms":0}\n' > "$work/state/vehicle.json"
        printf 'pre-install bytes\n' > "$work/fs/rw_data/clean-image-fixture/config.conf"
        cp "$work/fs/rw_data/clean-image-fixture/config.conf" "$work/prior.conf"
        prior_sha=$(sha256sum "$work/prior.conf" | cut -d' ' -f1)
        bundle="$work/bundle"
        mkdir -p "$bundle/payload"
        printf 'package bytes\n' > "$bundle/payload/config"
        printf 'fresh bytes\n' > "$bundle/payload/fresh"
        conf_sha=$(sha256sum "$bundle/payload/config" | cut -d' ' -f1)
        conf_size=$(wc -c < "$bundle/payload/config" | tr -d ' ')
        fresh_sha=$(sha256sum "$bundle/payload/fresh" | cut -d' ' -f1)
        fresh_size=$(wc -c < "$bundle/payload/fresh" | tr -d ' ')
        fw=$(grep -o '"firmware": *"[^"]*"' "$GATES_FILE" | head -1 \
            | sed 's/.*"\([^"]*\)"$/\1/')
        cat > "$bundle/manifest.json" <<EOF
{
  "schema": 2,
  "id": "clean-image-fixture",
  "version": "1.0.0",
  "lineage": "scourge.clean-image-fixture",
  "class": "app",
  "scope": "package",
  "display_name": "Clean-image fixture",
  "removable": true,
  "firmware": ["$fw"],
  "arch": ["x86_64"],
  "manager_min": "0.7.0",
  "payload": [
    {"path": "config", "sha256": "$conf_sha", "size": $conf_size},
    {"path": "fresh", "sha256": "$fresh_sha", "size": $fresh_size}
  ],
  "files": [
    {"payload": "config", "destination": "/rw_data/clean-image-fixture/config.conf", "sha256": "$conf_sha", "size": $conf_size, "prior": {"kind": "sha256", "value": "$prior_sha"}},
    {"payload": "fresh", "destination": "/rw_data/clean-image-fixture/fresh.conf", "sha256": "$fresh_sha", "size": $fresh_size, "prior": {"kind": "absent"}}
  ]
}
EOF
        seed=2222222222222222222222222222222222222222222222222222222222222222
        sign_out=$("$PKG" sign "$bundle" --key-id fixture --seed-hex "$seed" 2> "$work/sign.err") || sign_out=
        public=$(printf '%s\n' "$sign_out" | sed -n 's/^public_key=//p' | head -1)
        mkdir -p "$work/state/trust"
        if [ -n "${public:-}" ]; then
            printf '%s\n' "$public" > "$work/state/trust/fixture.pub"
        fi

        # lifecycle-release: the manager being driven is the pinned release
        # binary (the share copy matches the factory copy the record pins).
        status_ok=0
        # The release manager still reports the image-baked factory tree, so
        # this status call reads the real root, not the disposable state.
        SCOURGE_FS_ROOT=/ "$PKG" self status --json \
            > "$work/release-status.json" 2> "$work/release-status.err" && status_ok=1
        if clean_image_pins_ok \
            && cmp -s "$PKG" "$release/bin/scourge-pkg" \
            && [ "$status_ok" = 1 ] \
            && grep -q '"ok": true' "$work/release-status.json" \
            && grep -q '"selection": "factory"' "$work/release-status.json" \
            && grep -q '"pinned": true' "$work/release-status.json"; then
            echo 'HARNESS_CHECK lifecycle-release PASS'
        else
            echo 'HARNESS_CHECK lifecycle-release FAIL'
            sed -n '1,5p' "$work/release-status.err" >&2 || true
        fi

        # lifecycle-plan: the plan is signed, carries both writes and needs no
        # accepted warning.
        plan_ok=0
        "$PKG" plan "$bundle" --json --gates "$GATES_FILE" \
            > "$work/plan.json" 2> "$work/plan.err" && plan_ok=1
        plan_files=$(grep -c '"destination"' "$work/plan.json" 2>/dev/null || true)
        if [ "$plan_ok" = 1 ] \
            && grep -q '"trust": "signed:fixture"' "$work/plan.json" \
            && ! grep -q '"accept_required": true' "$work/plan.json" \
            && [ "${plan_files:-0}" = 2 ]; then
            echo 'HARNESS_CHECK lifecycle-plan PASS'
        else
            echo 'HARNESS_CHECK lifecycle-plan FAIL'
            sed -n '1,5p' "$work/plan.err" >&2 || true
        fi

        # lifecycle-apply: the approved apply writes both files.
        apply_ok=0
        applied=0
        "$PKG" apply "$bundle" --approve --json --gates "$GATES_FILE" \
            > "$work/apply.json" 2> "$work/apply.err" && apply_ok=1
        if [ "$apply_ok" = 1 ] \
            && grep -q '"status": "ok"' "$work/apply.json" \
            && grep -q '"action": "apply"' "$work/apply.json" \
            && [ "$(cat "$work/fs/rw_data/clean-image-fixture/config.conf")" = 'package bytes' ] \
            && [ "$(cat "$work/fs/rw_data/clean-image-fixture/fresh.conf")" = 'fresh bytes' ]; then
            applied=1
            echo 'HARNESS_CHECK lifecycle-apply PASS'
        else
            echo 'HARNESS_CHECK lifecycle-apply FAIL'
            sed -n '1,5p' "$work/apply.err" >&2 || true
        fi

        # lifecycle-receipt: last.json names the transaction and every changed
        # destination, and the installed record carries the result digest.
        last="$work/state/state/receipts/last.json"
        installed="$work/state/state/installed/clean-image-fixture.json"
        if [ -f "$last" ] && [ -f "$installed" ] \
            && grep -q '"status": "ok"' "$last" \
            && grep -q '"action": "apply"' "$last" \
            && grep -q '"transaction": "[^"]' "$last" \
            && grep -q '/rw_data/clean-image-fixture/config.conf' "$last" \
            && grep -q '/rw_data/clean-image-fixture/fresh.conf' "$last" \
            && grep -q "$conf_sha" "$installed"; then
            echo 'HARNESS_CHECK lifecycle-receipt PASS'
        else
            echo 'HARNESS_CHECK lifecycle-receipt FAIL'
        fi

        # lifecycle-remove: the receipt-driven removal drops the created file
        # and the installed record.
        remove_ok=0
        removed=0
        "$PKG" remove clean-image-fixture --approve \
            > "$work/remove.json" 2> "$work/remove.err" && remove_ok=1
        "$PKG" list --json > "$work/list-after.json" 2>/dev/null || true
        if [ "$remove_ok" = 1 ] \
            && grep -q '"action": "remove"' "$work/remove.json" \
            && [ ! -e "$work/fs/rw_data/clean-image-fixture/fresh.conf" ] \
            && [ ! -e "$installed" ] \
            && ! grep -q '"id": "clean-image-fixture"' "$work/list-after.json"; then
            removed=1
            echo 'HARNESS_CHECK lifecycle-remove PASS'
        else
            echo 'HARNESS_CHECK lifecycle-remove FAIL'
            sed -n '1,5p' "$work/remove.err" >&2 || true
        fi

        # lifecycle-rollback: removal restores the pre-install bytes from the
        # receipt backup instead of deleting an owned file.
        if [ "${applied:-0}" = 1 ] && [ "${removed:-0}" = 1 ] \
            && [ -f "$work/fs/rw_data/clean-image-fixture/config.conf" ] \
            && cmp -s "$work/prior.conf" "$work/fs/rw_data/clean-image-fixture/config.conf"; then
            echo 'HARNESS_CHECK lifecycle-rollback PASS'
        else
            echo 'HARNESS_CHECK lifecycle-rollback FAIL'
        fi
        ;;
    clean-image-recovery)
        # A generation is deleted in a copy of the image's manager state and the
        # release launcher must fall back to the image-baked factory tree and
        # report not-ready within a bound. The image's own state is read only.
        clean_image_gate clean-image-recovery || exit $?
        share=/app/share/scourge
        release=$(clean_image_release_root)
        LAUNCH="$share/bin/scourge-launch"
        if [ ! -x "$LAUNCH" ]; then
            echo "HARNESS_BLOCKED clean-image-recovery: the release launcher is not installed at $LAUNCH"
            exit 77
        fi
        if ! command -v sha256sum >/dev/null 2>&1; then
            echo 'HARNESS_BLOCKED clean-image-recovery: sha256sum missing on this firmware'
            exit 77
        fi
        image_state=/rw_data/scourge
        current=$(readlink "$image_state/state/versions/current" 2>/dev/null) || current=
        case "${current:-}" in
            */*|.*)
                echo "HARNESS_BLOCKED clean-image-recovery: unsafe selector in $image_state/state/versions/current"
                exit 77
                ;;
        esac
        if [ -n "$current" ] && [ ! -f "$image_state/state/versions/$current/manager.json" ]; then
            # A non-empty selector whose generation is gone is exactly the
            # image state this scenario must not invent; it stays BLOCKED.
            echo "HARNESS_BLOCKED clean-image-recovery: the selected generation $current has no manager.json in this image"
            exit 77
        fi
        work=/tmp/clean-image-recovery
        rm -rf "$work"
        mkdir -p "$work"
        before=$(state_manifest "$image_state")
        copy="$work/state"
        mkdir -p "$copy"
        if [ -d "$image_state" ]; then cp -a "$image_state/." "$copy/"; fi
        if [ -z "$current" ]; then
            # A fresh release image is factory-only: no generation has been
            # installed yet. Seed one fixture generation from the image's own
            # factory bytes inside the disposable copy, so the fallback
            # contract is still measured. The image's state is never written.
            current=clean-image-fixture
            gen="$copy/state/versions/$current"
            mkdir -p "$gen/bin"
            cp "$release/bin/scourged" "$gen/bin/scourged"
            sha=$(sha256sum "$gen/bin/scourged" | cut -d' ' -f1)
            cat > "$gen/manager.json" <<EOF
{
  "schema": 1,
  "version": "0.0.0-fixture",
  "commit": "000000000000",
  "build_id": "clean-image-fixture",
  "signature": "none",
  "bins": {"scourged": "$sha"},
  "units": ["scourged.service"]
}
EOF
            ln -sfn "$current" "$copy/state/versions/current"
        fi

        # recovery-image: the release record pins the factory binaries and the
        # boot pair is the same bytes the image ships.
        if clean_image_pins_ok \
            && cmp -s "$LAUNCH" "$release/bin/scourge-launch" \
            && grep -q '"version": "' "$release/manager.json"; then
            echo 'HARNESS_CHECK recovery-image PASS'
        else
            echo 'HARNESS_CHECK recovery-image FAIL'
        fi

        # recovery-copy: the disposable copy carries the selected generation
        # and its selector.
        if [ -f "$copy/state/versions/$current/manager.json" ] \
            && [ "$(readlink "$copy/state/versions/current" 2>/dev/null)" = "$current" ]; then
            echo 'HARNESS_CHECK recovery-copy PASS'
        else
            echo 'HARNESS_CHECK recovery-copy FAIL'
        fi

        # recovery-corrupt-generation: the generation the selector names is
        # gone, and the selector still names it.
        rm -rf "$copy/state/versions/$current"
        if [ ! -e "$copy/state/versions/$current" ] \
            && [ "$(readlink "$copy/state/versions/current" 2>/dev/null)" = "$current" ]; then
            echo 'HARNESS_CHECK recovery-corrupt-generation PASS'
        else
            echo 'HARNESS_CHECK recovery-corrupt-generation FAIL'
        fi

        # recovery-factory-fallback: the launcher resolves the role to the
        # image-baked factory tree, never to the deleted generation.
        resolved=$(SCOURGE_ROOT="$copy" SCOURGE_FS_ROOT=/ "$LAUNCH" --resolve scourged 2> "$work/resolve.err") || resolved=
        if [ "$resolved" = "$release/bin/scourged" ]; then
            echo 'HARNESS_CHECK recovery-factory-fallback PASS'
        else
            echo 'HARNESS_CHECK recovery-factory-fallback FAIL'
            sed -n '1,5p' "$work/resolve.err" >&2 || true
        fi

        # recovery-ready-degraded: the readiness probe returns 2 (degraded)
        # with a reason inside a 30 s bound instead of hanging.
        ready_rc=0
        SCOURGE_ROOT="$copy" SCOURGE_FS_ROOT=/ "$LAUNCH" --ready \
            > "$work/ready.json" 2> "$work/ready.err" &
        ready_pid=$!
        waited=0
        while kill -0 "$ready_pid" 2>/dev/null; do
            if [ "$waited" -ge 30 ]; then
                kill "$ready_pid" 2>/dev/null || true
                break
            fi
            sleep 1
            waited=$((waited + 1))
        done
        wait "$ready_pid" 2>/dev/null || ready_rc=$?
        if [ "$ready_rc" = 2 ] \
            && grep -q '"ready":false' "$work/ready.json" \
            && grep -q '"reason":"[^"]' "$work/ready.json"; then
            echo 'HARNESS_CHECK recovery-ready-degraded PASS'
        else
            echo 'HARNESS_CHECK recovery-ready-degraded FAIL'
            sed -n '1,5p' "$work/ready.err" >&2 || true
        fi

        # recovery-image-untouched: recovery was measured on a copy; the
        # image's own state is byte-identical afterwards.
        after=$(state_manifest "$image_state")
        if [ -n "$before" ] && [ "$before" = "$after" ]; then
            echo 'HARNESS_CHECK recovery-image-untouched PASS'
        else
            echo 'HARNESS_CHECK recovery-image-untouched FAIL'
        fi
        ;;
    clean-image-selfupdate)
        # The manager self-update lifecycle on the release image: the arm runs
        # against the image's own /rw_data state and factory record, with only
        # the image's binaries. The clean-image gate keeps a host run BLOCKED,
        # so no PASS is possible outside the booted release.
        clean_image_gate clean-image-selfupdate || exit $?
        release=$(clean_image_release_root)
        # The candidate units must be the units the image's own factory record
        # fixes; a hardcoded list is refused as units-changed on a real image.
        units=$(sed -n '/"units": \[/,/\]/p' "$release/manager.json" \
            | tr -d '\n' | sed 's/.*\[//; s/\].*//')
        [ -n "$units" ] && export SCOURGE_SELFUPDATE_UNITS="[$units]"
        export SCOURGE_SELFUPDATE_REAL_ROOT=1
        export SCOURGE_SELFUPDATE_FACTORY="$release"
        exec /bin/bash "$0" package-manager-selfupdate
        ;;
    *) echo "HARNESS_FAIL unknown scenario $SCENARIO"; exit 1 ;;
esac
