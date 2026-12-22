#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline installer/restore test. Uses a fake root tree and stub system tools.
set -eu
# Ownership/service checks need root semantics and a vcan interface; re-exec
# in a private user+net namespace when invoked as an unprivileged developer.
if [ "$(id -u)" != 0 ] && [ "${SCOURGE_INSTALLER_TEST_USERNS:-0}" != 1 ]; then
    if ! command -v unshare >/dev/null 2>&1; then
        echo "installer tests require root or unshare -Urn" >&2
        exit 1
    fi
    export SCOURGE_INSTALLER_TEST_USERNS=1
    exec unshare -Urn sh -c '
        set -e
        ip link set lo up
        ip link add dev vcan0 type vcan
        ip link set vcan0 up
        exec sh "$0" "$@"
    ' "$0" "$@"
fi
HERE=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
USB=${1:-/tmp/battery_usb}
FAKE=$(mktemp -d /tmp/battery_fake.XXXXXX)
STUB=$(mktemp -d /tmp/battery_stub.XXXXXX)
stop_test_daemons() {
    for pf in "$FAKE/rw_data/battery/power.pid" "$FAKE/rw_data/battery/battery.pid"; do
        if [ -f "$pf" ]; then
            pid=$(cat "$pf" 2>/dev/null || true)
            if [ -n "$pid" ]; then
                kill "$pid" 2>/dev/null || true
                i=0
                while [ "$i" -lt 20 ] && [ -e "/proc/$pid" ]; do
                    sleep 0.05
                    i=$((i + 1))
                done
            fi
            rm -f "$pf"
        fi
    done
    for p in /proc/[0-9]*; do
        [ -r "$p/exe" ] || continue
        case "$(readlink "$p/exe" 2>/dev/null || true)" in
            "$FAKE/rw_data/battery/battery_daemon"|"$FAKE/rw_data/battery/battery_daemon (deleted)"|"$FAKE/rw_data/battery/power-telemetryd"|"$FAKE/rw_data/battery/power-telemetryd (deleted)")
                kill "${p#/proc/}" 2>/dev/null || true ;;
        esac
    done
}
cleanup() {
    stop_test_daemons
    rm -rf "$FAKE" "$STUB"
}
trap cleanup EXIT

QML="$FAKE/app/share/AppHomeScreen/qml_eco3.0"
RW="$FAKE/rw_data/battery"
SVC="$FAKE/etc/systemd/system/battery-daemon.service"
POWER_SVC="$FAKE/etc/systemd/system/power-telemetryd.service"
mkdir -p "$QML/HomeScreen" "$QML/component" "$FAKE/etc/systemd/system"
printf 'device %s ext4 rw 0 0\n' "$FAKE" > "$FAKE/mounts"
export INSTALL_IO_ROOT="$FAKE" INSTALL_IO_MOUNTS="$FAKE/mounts"
cp "$HERE/backup/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
   "$QML/HomeScreen/"

for t in dbus-send dbus-monitor pidof; do
    printf '#!/bin/sh\nexit 0\n' > "$STUB/$t"
    chmod +x "$STUB/$t"
done
cat > "$STUB/systemctl" <<'SYSTEMCTL'
#!/bin/sh
[ "${SYSTEMCTL_FAIL:-0}" = 1 ] && exit 1
rw=${BATTERY_RW_DIR:?}
case "$*" in
  "restart power-telemetryd.service")
    [ -f "$rw/power.pid" ] && kill "$(cat "$rw/power.pid" 2>/dev/null)" 2>/dev/null || true
    mkdir -p "$rw/run"
    "$rw/power-telemetryd" --iface vcan0 --aux-iface '' --no-gps --port 0 \
      --socket "$rw/run/feed.sock" \
      --micom-bin "$rw/bin/CANService" --dbus-monitor "$rw/bin/dbus-monitor" \
      >/dev/null 2>&1 &
    echo $! > "$rw/power.pid"
    ;;
  "restart battery-daemon.service")
    [ -f "$rw/battery.pid" ] && kill "$(cat "$rw/battery.pid" 2>/dev/null)" 2>/dev/null || true
    "$rw/battery_daemon" --feed-socket "$rw/run/feed.sock" --port 0 \
      --status-file "$rw/status.json" \
      --micom-send "$rw/bin/micom-send" --micom-bin "$rw/bin/CANService" \
      --dbus-monitor "$rw/bin/dbus-monitor" >/dev/null 2>&1 &
    echo $! > "$rw/battery.pid"
    ;;
  "disable --now battery-daemon.service"|"stop battery-daemon.service")
    if [ -f "$rw/battery.pid" ]; then
        kill "$(cat "$rw/battery.pid" 2>/dev/null)" 2>/dev/null || true
        rm -f "$rw/battery.pid"
    fi
    ;;
  "disable --now power-telemetryd.service"|"stop power-telemetryd.service")
    if [ -f "$rw/power.pid" ]; then
        kill "$(cat "$rw/power.pid" 2>/dev/null)" 2>/dev/null || true
        rm -f "$rw/power.pid"
    fi
    ;;
esac
exit 0
SYSTEMCTL
chmod +x "$STUB/systemctl"
cp "$STUB/systemctl" "$STUB/systemctl.ok"
printf '#!/bin/sh\nprintf "%%s\\n" "$*" >> "$CHSMACK_LOG"\nexit 0\n' > "$STUB/chsmack"
printf '#!/bin/sh\nif [ "${BAD_LABEL:-0}" = 1 ]; then echo Privileged; else echo _; fi\n' > "$STUB/getfattr"
chmod +x "$STUB/chsmack" "$STUB/getfattr"

run() {
    CHSMACK_LOG="$STUB/chsmack.log" \
    BATTERY_SMACK_SELF="${TEST_SMACK_SELF:-_}" \
    BATTERY_DAEMON_SMACK="${TEST_DAEMON_SMACK:-_}" \
    BATTERY_PATH="$STUB:/usr/bin:/bin" \
    BATTERY_QML_ROOT="$FAKE/app/share/AppHomeScreen" \
    BATTERY_RW_DIR="$RW" \
    BATTERY_SERVICE="$SVC" \
    BATTERY_POWER_SERVICE="$POWER_SVC" \
    USB_DIR="$USB" \
    sh "$1"
}

echo "== first install =="
run "$USB/run_stuff.sh"
cat "$USB/run_stuff_result.txt"
grep -q 'status=OK' "$USB/run_stuff_result.txt"
grep -q 'variant=plain' "$USB/run_stuff_result.txt"
grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
test -f "$QML/HomeScreen/BatteryPage.qml"
test -f "$QML/component/BatterySwitch.qml"
test -f "$QML/component/BatteryTile.qml"
test -f "$FAKE/app/share/AppHomeScreen/battery/battery_icon_n.png"
test -f "$RW/battery_daemon"
test -f "$RW/power-telemetryd"
test -f "$POWER_SVC"
grep -q -- '--socket /run/power-telemetry/feed.sock' "$POWER_SVC"
grep -q -- '/rw_data/battery/power-telemetryd' "$POWER_SVC"
grep -q -- '--dbus-monitor /rw_data/battery/bin/dbus-monitor' "$POWER_SVC"
if grep -q -- '/usr/bin/dbus-monitor' "$POWER_SVC"; then
    echo "legacy power-telemetry unit uses un-stamped dbus-monitor" >&2
    exit 1
fi
grep -q -- '--feed-socket /run/power-telemetry/feed.sock' "$SVC"
grep -q -- "-e _ $RW/power-telemetryd" "$STUB/chsmack.log"
test -f "$RW/bin/CANService"
test -f "$RW/bin/micom-send"
test -f "$RW/bin/dbus-monitor"
grep -q 'SetCANFixedMicomRecv' "$RW/bin/micom-send"
grep -q '^fixed)' "$RW/bin/micom-send"
# The fixed-mode interface other first-party apps use (Tweaks blue light).
cat > "$RW/bin/CANService" <<'CANEOF'
#!/bin/sh
printf '%s\n' "$*" >> "$CAN_LOG"
exit 0
CANEOF
chmod +x "$RW/bin/CANService"
CAN_LOG="$STUB/can.log" "$RW/bin/micom-send" fixed 0x06 0x3f 26 2 2
grep -q 'SetCANFixedMicomRecv array:byte:0x06,0x3f int32:26 int32:2 int32:2' "$STUB/can.log"
CAN_LOG="$STUB/can.log" "$RW/bin/micom-send" raw array:byte:0x04,0xa2,0x08,0xff
grep -q 'SetCANMicomRecv array:byte:0x04,0xa2,0x08,0xff' "$STUB/can.log"
# Transport classification: a missing reply is normal (the factory senders
# use no-reply), but a real D-Bus error must reach the caller.
cat > "$RW/bin/CANService" <<'CANEOF'
#!/bin/sh
echo 'Error org.freedesktop.DBus.Error.NoReply: Did not receive a reply.' >&2
exit 1
CANEOF
chmod +x "$RW/bin/CANService"
CAN_LOG="$STUB/can.log" "$RW/bin/micom-send" raw array:byte:0x00,0xc7,0x08 || {
    echo "NoReply must still count as queued" >&2; exit 1; }
cat > "$RW/bin/CANService" <<'CANEOF'
#!/bin/sh
echo 'Error org.freedesktop.DBus.Error.ServiceUnknown: no owner' >&2
exit 1
CANEOF
chmod +x "$RW/bin/CANService"
if CAN_LOG="$STUB/can.log" "$RW/bin/micom-send" raw array:byte:0x00,0xc7,0x08; then
    echo "ServiceUnknown must exit non-zero" >&2
    exit 1
fi
printf '#!/bin/sh\nexit 0\n' > "$RW/bin/CANService"
chmod +x "$RW/bin/CANService"
test -f "$RW/smack_expected"
[ "$(cat "$RW/smack_expected")" = _ ]
grep -q "smack_self=_" "$USB/run_stuff_result.txt"
grep -q "daemon_smack=_" "$USB/run_stuff_result.txt"
grep -q "smack_check=ok" "$USB/run_stuff_result.txt"
grep -q -- "-e _ $RW/battery_daemon" "$STUB/chsmack.log"
grep -q -- "-e _ $RW/bin/CANService" "$STUB/chsmack.log"
grep -q -- "-e _ $RW/bin/micom-send" "$STUB/chsmack.log"
grep -q -- "-e _ $RW/bin/dbus-monitor" "$STUB/chsmack.log"
test -f "$SVC"
echo "first install OK"

echo "== reinstall (already patched) =="
run "$USB/run_stuff.sh"
grep -q 'already_patched=1' "$USB/run_stuff_result.txt"
echo "reinstall OK"

echo "== restore =="
stop_test_daemons
# Restore must signal the legacy copy (even with a 16-char name whose comm is
# truncated) while leaving a managed package binary of the same name alone.
mkdir -p "$FAKE/app/share/scourge/packages/power-telemetry/bin"
cp /bin/sleep "$RW/power-telemetryd"
cp /bin/sleep "$FAKE/app/share/scourge/packages/power-telemetry/bin/power-telemetryd"
"$RW/power-telemetryd" 30 &
LEGACY_PID=$!
"$FAKE/app/share/scourge/packages/power-telemetry/bin/power-telemetryd" 30 &
MANAGED_PID=$!
sleep 0.1
run "$USB/run_stuff_restore.sh"
cat "$USB/run_stuff_result.txt"
grep -q 'status=OK' "$USB/run_stuff_result.txt"
if [ -r "/proc/$LEGACY_PID/stat" ] && [ "$(awk '{print $3}' "/proc/$LEGACY_PID/stat" 2>/dev/null)" != "Z" ]; then
    echo "restore left legacy power-telemetryd running" >&2
    kill "$LEGACY_PID" "$MANAGED_PID" 2>/dev/null || true
    exit 1
fi
wait "$LEGACY_PID" 2>/dev/null || true
if ! kill -0 "$MANAGED_PID" 2>/dev/null; then
    echo "restore killed managed power-telemetryd" >&2
    exit 1
fi
kill "$MANAGED_PID" 2>/dev/null || true
wait "$MANAGED_PID" 2>/dev/null || true
if grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "restore left the marker behind" >&2
    exit 1
fi
test ! -f "$QML/HomeScreen/BatteryPage.qml"
test ! -f "$QML/component/BatterySwitch.qml"
test ! -f "$QML/component/BatteryTile.qml"
test ! -f "$SVC"
test ! -f "$POWER_SVC"
test ! -f "$RW/power-telemetryd"
echo "restore OK"

echo "== hello coexistence =="
cp "$HERE/backup/hello/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
   "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
run "$USB/run_stuff.sh"
cat "$USB/run_stuff_result.txt"
grep -q 'variant=hello' "$USB/run_stuff_result.txt"
grep -q 'hello_mismatch=0' "$USB/run_stuff_result.txt"
grep -q 'HELLO_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'HelloTile' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
echo "hello coexistence OK"

echo "== restore after hello =="
run "$USB/run_stuff_restore.sh"
grep -q 'HELLO_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
if grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "restore removed battery but damaged hello" >&2
    exit 1
fi
echo "hello restore OK"

echo "== wifi coexistence =="
WIFI_QML="$HERE/../wifi/artifacts/qml/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.hello_wifi.qml"
if [ ! -f "$WIFI_QML" ]; then
    echo "wifi fixture not present (wifi package QML artifacts not shipped); skipping"
else
cp "$WIFI_QML" \
   "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
run "$USB/run_stuff.sh"
cat "$USB/run_stuff_result.txt"
grep -q 'status=OK' "$USB/run_stuff_result.txt"
grep -q 'variant=hello_wifi' "$USB/run_stuff_result.txt"
grep -q 'WIFI_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'HELLO_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'firstEmptySlot' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'id: wifiTile1' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'id: batteryTile1' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
echo "wifi coexistence OK"

echo "== restore after wifi =="
run "$USB/run_stuff_restore.sh"
grep -q 'WIFI_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
grep -q 'HELLO_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
if grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "restore removed battery but damaged wifi/hello" >&2
    exit 1
fi
echo "wifi restore OK"
fi

echo "== smack label gate (negative) =="
if BAD_LABEL=1 run "$USB/run_stuff.sh"; then
    echo "installer accepted a wrong SMACK exec label" >&2
    exit 1
fi
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
grep -q 'exec label readback failed' "$USB/run_stuff_result.txt"
echo "smack gate OK"

echo "== smack runtime gate (negative) =="
if TEST_DAEMON_SMACK=Privileged run "$USB/run_stuff.sh"; then
    echo "installer accepted a daemon running outside the installer label" >&2
    exit 1
fi
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
grep -q 'smack_check=mismatch' "$USB/run_stuff_result.txt"
echo "smack runtime gate OK"

echo "== manager-owned unit guard (installer) =="
# A manager-lane unit at the legacy path must be preserved and refuse the
# install with a non-OK status instead of being clobbered.
cat > "$POWER_SVC" <<'EOF'
[Unit]
Description=SCOURGE Power Telemetry feed (manager lane)
ConditionPathExists=/app/share/scourge/packages/power-telemetry/bin/power-telemetryd
[Service]
ExecStart=/app/share/scourge/packages/power-telemetry/bin/power-telemetryd
EOF
cp "$POWER_SVC" "$STUB/mgr-power.orig"
if run "$USB/run_stuff.sh"; then
    echo "installer ran over a manager-owned unit" >&2
    exit 1
fi
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
grep -q 'manager-owned unit preserved' "$USB/run_stuff_result.txt"
cmp -s "$POWER_SVC" "$STUB/mgr-power.orig" || {
    echo "installer modified a manager-owned unit" >&2
    exit 1
}
rm -f "$POWER_SVC"
echo "manager-owned installer guard OK"

echo "== systemctl failure propagates to status =="
printf '#!/bin/sh\nexit 1\n' > "$STUB/systemctl"
chmod +x "$STUB/systemctl"
if run "$USB/run_stuff.sh"; then
    echo "installer reported OK despite a failing systemctl" >&2
    exit 1
fi
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
cp "$STUB/systemctl.ok" "$STUB/systemctl"
chmod +x "$STUB/systemctl"
# The detached fallback runs the real daemon binaries on the host; stop any
# it left running so later cases see a clean process table.
for p in /proc/[0-9]*; do
    [ -r "$p/exe" ] || continue
    case "$(readlink "$p/exe" 2>/dev/null || true)" in
        "$RW/battery_daemon"|"$RW/battery_daemon (deleted)"|"$RW/power-telemetryd"|"$RW/power-telemetryd (deleted)")
            kill "${p#/proc/}" 2>/dev/null || true ;;
    esac
done
echo "systemctl failure gate OK"

echo "== missing daemon processes fail the install =="
for p in /proc/[0-9]*; do
    [ -r "$p/exe" ] || continue
    case "$(readlink "$p/exe" 2>/dev/null || true)" in
        "$RW/battery_daemon"|"$RW/battery_daemon (deleted)"|"$RW/power-telemetryd"|"$RW/power-telemetryd (deleted)")
            kill "${p#/proc/}" 2>/dev/null || true ;;
    esac
done
rm -f "$RW/power.pid" "$RW/battery.pid"
printf '#!/bin/sh\nexit 0\n' > "$STUB/systemctl"
chmod +x "$STUB/systemctl"
if run "$USB/run_stuff.sh"; then
    echo "installer reported OK without live daemons" >&2
    exit 1
fi
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
grep -Eq 'daemon_fresh=no-daemon|power_telemetry_fresh=no-daemon' "$USB/run_stuff_result.txt"
cp "$STUB/systemctl.ok" "$STUB/systemctl"
chmod +x "$STUB/systemctl"
echo "no-daemon freshness gate OK"

echo "== manager-owned unit guard (restore) =="
# Re-establish a legacy install, then fence manager-owned units at both
# legacy unit paths: restore must preserve them and report the conflict.
run "$USB/run_stuff.sh"
grep -q 'status=OK' "$USB/run_stuff_result.txt"
cat > "$SVC" <<'EOF'
[Unit]
Description=Battery preconditioning daemon (manager lane)
ConditionPathExists=/app/share/scourge/packages/battery/bin/battery_daemon
[Service]
ExecStart=/app/share/scourge/packages/battery/bin/battery_daemon
EOF
cat > "$POWER_SVC" <<'EOF'
[Unit]
Description=SCOURGE Power Telemetry feed (manager lane)
ConditionPathExists=/app/share/scourge/packages/power-telemetry/bin/power-telemetryd
[Service]
ExecStart=/app/share/scourge/packages/power-telemetry/bin/power-telemetryd
EOF
cp "$SVC" "$STUB/mgr-svc.orig"
cp "$POWER_SVC" "$STUB/mgr-power.orig"
run "$USB/run_stuff_restore.sh"
cat "$USB/run_stuff_result.txt"
grep -q 'status=CONFLICT' "$USB/run_stuff_result.txt"
grep -q 'preserved_manager=.*battery-daemon.service' "$USB/run_stuff_result.txt"
grep -q 'preserved_manager=.*power-telemetryd.service' "$USB/run_stuff_result.txt"
cmp -s "$SVC" "$STUB/mgr-svc.orig" || {
    echo "restore removed a manager-owned battery unit" >&2
    exit 1
}
cmp -s "$POWER_SVC" "$STUB/mgr-power.orig" || {
    echo "restore removed a manager-owned power unit" >&2
    exit 1
}
if grep -q 'BATTERY_PAYLOAD_260128' "$QML/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"; then
    echo "restore left the legacy QML marker behind" >&2
    exit 1
fi
rm -f "$SVC" "$POWER_SVC"
echo "manager-owned restore guard OK"

echo "== restore service failure propagates to status =="
run "$USB/run_stuff.sh"
grep -q 'status=OK' "$USB/run_stuff_result.txt"
SYSTEMCTL_FAIL=1
export SYSTEMCTL_FAIL
if run "$USB/run_stuff_restore.sh"; then
    echo "restore reported OK despite failing systemctl cleanup" >&2
    exit 1
fi
unset SYSTEMCTL_FAIL
grep -q 'status=FAIL' "$USB/run_stuff_result.txt"
grep -q 'services=FAIL' "$USB/run_stuff_result.txt"
echo "restore service failure gate OK"

echo "ALL INSTALLER TESTS PASSED"
