#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# BATTERY_PAYLOAD_RESTORE_REV=1
# Restore the QML and remove the Battery app.
#
# The loader MD5-gates run_stuff.sh, so copy this file over run_stuff.sh on the
# stick (or rename it) to run it.
set -u
PATH="${BATTERY_PATH:-/bin:/sbin:/usr/bin:/usr/sbin}"
USB_DIR="${USB_DIR:-/media/usb}"
PAYLOAD="$USB_DIR/payload"
QML_ROOT="${BATTERY_QML_ROOT:-/app/share/AppHomeScreen}"
QML_DIR="$QML_ROOT/qml_eco3.0"
ASSET_DIR="$QML_ROOT/battery"
RW_DIR="${BATTERY_RW_DIR:-/rw_data/battery}"
LOG="$RW_DIR/restore.log"
OUT="$USB_DIR/run_stuff_result.txt"
SERVICE="${BATTERY_SERVICE:-/etc/systemd/system/battery-daemon.service}"
POWER_SERVICE="${BATTERY_POWER_SERVICE:-/etc/systemd/system/power-telemetryd.service}"
ADV="HomeScreen/QHMI_HomeScreenMain_Advanced.qml"

mkdir -p "$RW_DIR" 2>/dev/null
: > "$LOG" 2>/dev/null

log() { echo "$(date -u 2>/dev/null) $*" >> "$LOG" 2>/dev/null; }

result() {
    {
        echo "BATTERY_PAYLOAD_RESTORE"
        echo "time=$(date -u 2>/dev/null)"
        echo "usb=$USB_DIR"
        echo "uid=$(id -u 2>/dev/null)"
        echo "$@"
    } > "$OUT" 2>&1
    cp -f "$OUT" "$RW_DIR/result.txt" 2>/dev/null
}

fail() {
    log "FAIL: $*"
    result "status=FAIL" "error=$*"
    exit 1
}

mount -o remount,rw "$USB_DIR" 2>/dev/null || true
log "=== battery restore start ==="

# Remount rw first: disabling the unit removes a symlink under /etc.
(cd "$USB_DIR" && md5sum -c manifest.md5) > "$RW_DIR/restore-manifest.log" 2>&1 || fail "restore manifest check failed"
. "$PAYLOAD/lib/install_io.sh"
io_init || fail "cannot identify root mount"
trap 'io_restore_root || true' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
io_settle_root || fail "root filesystem is not stably writable"

# Manager-owned units (package-manager lane) are fenced off: a unit that
# references /app/share/scourge/packages is never disabled or removed here,
# and the preservation is reported in the result status.
service_manager_owned=0
power_manager_owned=0
if [ -f "$SERVICE" ] && grep -q '/app/share/scourge/packages/' "$SERVICE" 2>/dev/null; then
    service_manager_owned=1
fi
if [ -f "$POWER_SERVICE" ] && grep -q '/app/share/scourge/packages/' "$POWER_SERVICE" 2>/dev/null; then
    power_manager_owned=1
fi
preserved_manager=""
[ "$service_manager_owned" = 1 ] && preserved_manager="$preserved_manager $SERVICE"
[ "$power_manager_owned" = 1 ] && preserved_manager="$preserved_manager $POWER_SERVICE"
preserved_manager=${preserved_manager# }

# Stop and disable the daemons.  Only remove power-telemetryd.service when it
# is the legacy USB unit (managed packages install their own `/app/...` unit).
service_restore_status=OK
if command -v systemctl >/dev/null 2>&1; then
    if [ "$service_manager_owned" = 0 ] && [ -f "$SERVICE" ]; then
        systemctl disable --now battery-daemon.service >> "$LOG" 2>&1 || {
            log "ERROR: battery-daemon disable failed during restore"
            service_restore_status=FAIL
        }
    fi
    if [ "$power_manager_owned" = 0 ] && [ -f "$POWER_SERVICE" ] && grep -q '/rw_data/battery/power-telemetryd' "$POWER_SERVICE" 2>/dev/null; then
        systemctl disable --now power-telemetryd.service >> "$LOG" 2>&1 || {
            log "ERROR: power-telemetryd disable failed during restore"
            service_restore_status=FAIL
        }
    fi
fi
# Signal only this legacy installer's copies under $RW_DIR; a managed
# package daemon under /app/share/scourge/packages must stay untouched.
for p in /proc/[0-9]*; do
    [ -r "$p/exe" ] || continue
    _exe=$(readlink "$p/exe" 2>/dev/null || true)
    case "$_exe" in
        "$RW_DIR/battery_daemon"|"$RW_DIR/battery_daemon (deleted)"|\
        "$RW_DIR/power-telemetryd"|"$RW_DIR/power-telemetryd (deleted)")
            kill -TERM "${p#/proc/}" 2>/dev/null || true
            ;;
    esac
done
if [ "$service_manager_owned" = 0 ] && [ -f "$SERVICE" ]; then
    rm -f "$SERVICE" 2>/dev/null || {
        log "ERROR: cannot remove $SERVICE during restore"
        service_restore_status=FAIL
    }
fi
if [ "$power_manager_owned" = 0 ] && [ -f "$POWER_SERVICE" ] && grep -q '/rw_data/battery/power-telemetryd' "$POWER_SERVICE" 2>/dev/null; then
    rm -f "$POWER_SERVICE" 2>/dev/null || {
        log "ERROR: cannot remove $POWER_SERVICE during restore"
        service_restore_status=FAIL
    }
fi
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >> "$LOG" 2>&1 || {
        log "ERROR: daemon-reload failed during restore"
        service_restore_status=FAIL
    }
fi

# Restore the Advanced QML from the pre-install backup, else the 260128 ref.
restored=""
if [ -f "$RW_DIR/backup/latest/$ADV" ]; then
    io_copy "$RW_DIR/backup/latest/$ADV" "$QML_DIR/$ADV" || fail "restore failed"
    restored="backup-latest"
elif [ -f "$USB_DIR/backup_current/AppHomeScreen/qml_eco3.0/$ADV" ]; then
    io_copy "$USB_DIR/backup_current/AppHomeScreen/qml_eco3.0/$ADV" "$QML_DIR/$ADV" || fail "restore failed"
    restored="usb-backup-current"
elif [ -f "$USB_DIR/backup/AppHomeScreen/qml_eco3.0/$ADV" ]; then
    io_copy "$USB_DIR/backup/AppHomeScreen/qml_eco3.0/$ADV" "$QML_DIR/$ADV" || fail "restore failed"
    restored="usb-original"
else
    fail "no QML backup found"
fi
chmod 644 "$QML_DIR/$ADV" 2>/dev/null || true
chown root:root "$QML_DIR/$ADV" 2>/dev/null || true

rm -f "$QML_DIR/HomeScreen/BatteryPage.qml" 2>/dev/null || true
rm -f "$QML_DIR/component/BatterySwitch.qml" 2>/dev/null || true
rm -f "$QML_DIR/component/BatteryTile.qml" 2>/dev/null || true
rm -rf "$ASSET_DIR" 2>/dev/null || true
rm -f "$RW_DIR/battery_daemon" 2>/dev/null || true
rm -f "$RW_DIR/power-telemetryd" 2>/dev/null || true
rm -rf "$RW_DIR/bin" 2>/dev/null || true
rm -f "$RW_DIR/smack_expected" 2>/dev/null || true
rm -f "$RW_DIR/last_error_dump" "$RW_DIR/dump_result" 2>/dev/null || true

rm -rf /root/.cache/qtshadercache 2>/dev/null || true
rm -rf /root/.cache/AppHomeScreen 2>/dev/null || true
rm -rf /tmp/qmlcache 2>/dev/null || true
rm -rf /tmp/qt-qml-cache 2>/dev/null || true

sync
io_restore_root || fail "cannot restore root mount state"

# Restart AppHomeScreen.
restart="not-attempted"
launcher_pid=""
for p in /proc/[0-9]*; do
    [ -r "$p/comm" ] || continue
    if [ "$(cat "$p/comm" 2>/dev/null)" = "AppLauncher" ]; then
        launcher_pid="${p#/proc/}"
        break
    fi
done
if [ -n "$launcher_pid" ] && [ -r "/proc/$launcher_pid/environ" ]; then
    for var in DBUS_SESSION_BUS_ADDRESS XDG_RUNTIME_DIR WAYLAND_DISPLAY QT_QPA_PLATFORM; do
        val=$(tr '\0' '\n' < "/proc/$launcher_pid/environ" 2>/dev/null | grep "^$var=" | head -n 1 | cut -d= -f2-)
        [ -n "$val" ] && export "$var=$val"
    done
fi
if command -v dbus-send >/dev/null 2>&1; then
    dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
        com.lge.avn.applauncher.request.terminate int32:11 >> "$LOG" 2>&1 || true
    sleep 2
    restart="dbus-launch-failed"
    for i in 1 2 3; do
        if dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
            com.lge.avn.applauncher.request.launch int32:11 \
            string:AppHomeScreen string:/app/bin/AppHomeScreen >> "$LOG" 2>&1; then
            restart="dbus-ok"
            break
        fi
        sleep 2
    done
fi

restore_status=OK
[ -n "$preserved_manager" ] && restore_status=CONFLICT
# Required service cleanup failure overrides a conflict/OK status.
[ "$service_restore_status" = "OK" ] || restore_status=FAIL
# Required UI failure: AppHomeScreen must relaunch onto the restored QML.
[ "$restart" = "dbus-ok" ] || restore_status=FAIL
if [ "$restore_status" != "OK" ]; then
    log "restored=$restored restart=$restart services=$service_restore_status status=$restore_status preserved_manager=$preserved_manager"
    result "status=$restore_status" "restored=$restored" "restart=$restart" \
        "services=$service_restore_status" \
        "preserved_manager=$preserved_manager" "log=$LOG"
    [ "$restore_status" = "CONFLICT" ] && exit 0
    exit 1
fi
log "restored=$restored restart=$restart services=$service_restore_status"
result "status=OK" "restored=$restored" "restart=$restart" \
    "services=$service_restore_status" "log=$LOG"
exit 0
