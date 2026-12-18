#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Offline installer/restore test. Uses a fake root tree and stub system tools.
set -eu
HERE=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
USB=${1:-/tmp/battery_usb}
FAKE=$(mktemp -d /tmp/battery_fake.XXXXXX)
STUB=$(mktemp -d /tmp/battery_stub.XXXXXX)
trap 'rm -rf "$FAKE" "$STUB"' EXIT

QML="$FAKE/app/share/AppHomeScreen/qml_eco3.0"
RW="$FAKE/rw_data/battery"
SVC="$FAKE/etc/systemd/system/battery-daemon.service"
POWER_SVC="$FAKE/etc/systemd/system/power-telemetryd.service"
mkdir -p "$QML/HomeScreen" "$QML/component" "$FAKE/etc/systemd/system"
printf 'device %s ext4 rw 0 0\n' "$FAKE" > "$FAKE/mounts"
export INSTALL_IO_ROOT="$FAKE" INSTALL_IO_MOUNTS="$FAKE/mounts"
cp "$HERE/backup/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" \
   "$QML/HomeScreen/"

for t in systemctl dbus-send dbus-monitor pidof; do
    printf '#!/bin/sh\nexit 0\n' > "$STUB/$t"
    chmod +x "$STUB/$t"
done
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

echo "ALL INSTALLER TESTS PASSED"
