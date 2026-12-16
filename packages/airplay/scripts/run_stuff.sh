#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# AIRPLAY_PAYLOAD_REV=1
# SCOURGE AirPlay receiver installer (experimental).
#
# Copy the contents of out/usb to the root of a FAT/exFAT stick. The initial
# root failsafe runs this as root. It installs:
#   /rw_data/airplay/bin/airplay-receiver   (static musl)
#   /rw_data/airplay/bin/airplay-helper     (vendor-glibc helper)
#   /rw_data/airplay/config.json            (only if absent)
#   /etc/systemd/system/airplay-receiver.service
# It does not flash firmware, touch the updater/bootloader, or patch /app.
set -u
PATH="${AIRPLAY_PATH:-/bin:/sbin:/usr/bin:/usr/sbin}"
USB_DIR="${USB_DIR:-/media/usb}"
PAYLOAD="$USB_DIR/payload"
RW_DIR="${AIRPLAY_RW_DIR:-/rw_data/airplay}"
BIN_DIR="$RW_DIR/bin"
CONFIG="$RW_DIR/config.json"
LOG="$RW_DIR/install.log"
OUT="$USB_DIR/run_stuff_result.txt"
SERVICE="${AIRPLAY_SERVICE:-/etc/systemd/system/airplay-receiver.service}"
SMACK_SELF="${AIRPLAY_SMACK_SELF:-}"
NO_SYSTEMD="${AIRPLAY_NO_SYSTEMD:-0}"
# Test-only prefix for the vendor-path preflight. On the car this is empty and
# every path is absolute under /.
VENDOR_ROOT="${AIRPLAY_VENDOR_ROOT:-}"
QML_ROOT="${AIRPLAY_QML_ROOT:-/app/share/AppHomeScreen}"
QML_DIR="$QML_ROOT/qml_eco3.0"
ADV="HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
UI="${AIRPLAY_UI:-1}"

mkdir -p "$RW_DIR" "$RW_DIR/backup" 2>/dev/null
: > "$LOG" 2>/dev/null

log() { echo "$(date -u 2>/dev/null) $*" >> "$LOG" 2>/dev/null; }
result() {
    {
        echo "AIRPLAY_PAYLOAD"
        echo "time=$(date -u 2>/dev/null)"
        echo "usb=$USB_DIR"
        echo "uid=$(id -u 2>/dev/null)"
        echo "smack_self=${SMACK_SELF:-}"
        echo "$@"
    } > "$OUT" 2>&1
    cp -f "$OUT" "$RW_DIR/result.txt" 2>/dev/null
}
fail() {
    log "FAIL: $*"
    result "status=FAIL" "error=$*"
    exit 1
}

MD5SUM_BIN=$(command -v md5sum 2>/dev/null || command -v md5sum.coreutils 2>/dev/null || true)
[ -n "$MD5SUM_BIN" ] || fail "md5sum is missing"
export MD5SUM_BIN

smack_init() {
    if [ -n "${AIRPLAY_SMACK_SELF:-}" ]; then
        SMACK_SELF=$AIRPLAY_SMACK_SELF
        [ "$SMACK_SELF" = "_" ] || fail "expected SMACK floor label '_', got '$SMACK_SELF'"
        log "SMACK: using override label '$SMACK_SELF'"
        return 0
    fi
    grep -q ' smackfs ' /proc/mounts 2>/dev/null || fail "smackfs is not mounted (SMACK is required)"
    command -v chsmack >/dev/null 2>&1 || fail "chsmack missing (SMACK is required)"
    SMACK_SELF=$(cat /proc/self/attr/current 2>/dev/null | tr -d '\r\n')
    [ -n "$SMACK_SELF" ] || fail "cannot read /proc/self/attr/current"
    [ "$SMACK_SELF" = "_" ] || fail "expected SMACK floor label '_', got '$SMACK_SELF'"
    log "SMACK: installer label '$SMACK_SELF'"
}

json_number() {
    sed -n 's/.*"'"$1"'"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' "$CONFIG" 2>/dev/null | head -n 1
}
json_string() {
    sed -n 's/.*"'"$1"'"[[:space:]]*:[[:space:]]*"\([^"]*\)".*/\1/p' "$CONFIG" 2>/dev/null | head -n 1
}

set_exec_label() {
    _bin=$1
    chsmack -e "$SMACK_SELF" "$_bin" >> "$LOG" 2>&1 || fail "exec label failed: $_bin"
    _actual=$(getfattr -n security.SMACK64EXEC --only-values "$_bin" 2>/dev/null || true)
    if [ -z "$_actual" ]; then
        log "WARNING: cannot read back SMACK64EXEC for $_bin; trusting chsmack"
    elif [ "$_actual" != "$SMACK_SELF" ]; then
        fail "exec label readback failed: $_bin (expected '$SMACK_SELF', got '$_actual')"
    fi
    log "exec label ok: $_bin = ${_actual:-unverified}"
}

restart_home() {
    restart=not-attempted
    if [ "${AIRPLAY_NO_DBUS:-0}" = 1 ]; then
        restart=skipped:no-dbus
        return 0
    fi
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
            if [ -n "$val" ]; then export "$var=$val"; fi
        done
    fi
    if ! command -v dbus-send >/dev/null 2>&1; then
        restart=skipped:no-dbus
        return 0
    fi
    dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
        com.lge.avn.applauncher.request.terminate int32:11 >> "$LOG" 2>&1 || true
    sleep 2
    restart=dbus-launch-failed
    for i in 1 2 3; do
        if dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
            com.lge.avn.applauncher.request.launch int32:11 \
            string:AppHomeScreen string:/app/bin/AppHomeScreen >> "$LOG" 2>&1; then
            restart=dbus-ok
            break
        fi
        sleep 2
    done
    if [ "$restart" != dbus-ok ]; then
        for p in /proc/[0-9]*; do
            [ -r "$p/comm" ] || continue
            [ "$(cat "$p/comm" 2>/dev/null)" = "AppHomeScreen" ] && \
                kill -TERM "${p#/proc/}" 2>/dev/null || true
        done
        restart="$restart (reboot required if UI does not return)"
    fi
}

remove_qml() {
    ui=skipped
    restart=not-attempted
    [ -d "$QML_DIR" ] || { ui=skipped:no-qml; return 0; }
    cur="$QML_DIR/$ADV"
    if grep -q 'AIRPLAY_PAYLOAD_260128' "$cur" 2>/dev/null; then
        last=""
        for d in "$RW_DIR"/backup/*/; do
            [ -f "$d/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" ] || continue
            last="$d"
        done
        candidate="$last/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
        qmllint_bin=$(command -v qmllint 2>/dev/null || true)
        [ -n "$qmllint_bin" ] || qmllint_bin=/usr/bin/qt5/qmllint
        if [ -n "$last" ] && ! grep -q 'AIRPLAY_PAYLOAD_260128' "$candidate" 2>/dev/null && \
            { [ ! -x "$qmllint_bin" ] || \
              LD_LIBRARY_PATH="/app/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
              "$qmllint_bin" "$candidate" >> "$LOG" 2>&1; } && \
            io_copy "$candidate" "$cur"; then
            ui=removed
        else
            ui=disabled:patch-left
            return 0
        fi
    else
        ui=disabled
    fi
    io_remove "$QML_DIR/HomeScreen/AirPlayPage.qml" || true
    io_remove "$QML_DIR/component/AirPlayTile.qml" || true
    io_remove "$QML_ROOT/airplay/airplay_icon_n.png" || true
    io_remove "$QML_ROOT/airplay/airplay_icon_d.png" || true
    rmdir "$QML_ROOT/airplay" 2>/dev/null || true
    rm -rf /root/.cache/AppHomeScreen /root/.cache/qtshadercache \
        /tmp/qmlcache /tmp/qt-qml-cache 2>/dev/null || true
    restart_home
}

refresh_ui_files() {
    io_copy "$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/HomeScreen/AirPlayPage.qml" \
        "$QML_DIR/HomeScreen/AirPlayPage.qml" || { ui=copy-failed; return 1; }
    io_copy "$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/component/AirPlayTile.qml" \
        "$QML_DIR/component/AirPlayTile.qml" || { ui=copy-failed; return 1; }
    io_mkdir "$QML_ROOT/airplay" || { ui=asset-failed; return 1; }
    for f in "$PAYLOAD/assets/airplay/"*; do
        [ -f "$f" ] || continue
        io_asset "$f" "$QML_ROOT/airplay/$(basename "$f")"
    done
    chmod 0644 "$QML_DIR/HomeScreen/AirPlayPage.qml" \
        "$QML_DIR/component/AirPlayTile.qml" 2>/dev/null || true
    return 0
}

install_qml() {
    ui=skipped
    restart=not-attempted
    [ -d "$QML_DIR" ] || { ui=skipped:no-qml; return 0; }
    cur="$QML_DIR/$ADV"
    [ -f "$cur" ] || { ui=skipped:no-advanced; return 0; }
    if [ "$UI" != 1 ]; then
        remove_qml
        return 0
    fi

    if grep -q 'AIRPLAY_PAYLOAD_260128' "$cur" 2>/dev/null; then
        # Refresh the new UI files even on an already-patched base; only the
        # Advanced QML patch itself is idempotent.
        refresh_ui_files || return 0
        rm -rf /root/.cache/AppHomeScreen /root/.cache/qtshadercache \
            /tmp/qmlcache /tmp/qt-qml-cache 2>/dev/null || true
        restart_home
        ui=already
        return 0
    fi
    base_known=0
    if grep -qE 'HELLO_PAYLOAD_260128|WIFI_PAYLOAD_260128|BATTERY_PAYLOAD_260128|TWEAKS_PAYLOAD_260128' "$cur" 2>/dev/null; then
        base_known=1
    elif [ -f "$PAYLOAD/ref/stock_advanced.md5" ]; then
        cur_md5=$("$MD5SUM_BIN" "$cur" | cut -d' ' -f1)
        ref_md5=$(cat "$PAYLOAD/ref/stock_advanced.md5" 2>/dev/null | cut -d' ' -f1)
        [ -n "$cur_md5" ] && [ "$cur_md5" = "$ref_md5" ] && base_known=1
    fi
    if [ "$base_known" != 1 ]; then
        log "refusing unknown Advanced QML base: $cur"
        ui=failed:unknown-base
        return 0
    fi
    refresh_ui_files || return 0
    qml_backup="$BACKUP/HomeScreen"
    io_mkdir "$qml_backup" || { ui=backup-failed; return 0; }
    io_copy "$cur" "$qml_backup/QHMI_HomeScreenMain_Advanced.qml" || {
        ui=backup-failed; return 0;
    }

    patched="$RW_DIR/advanced.airplay.$$"
    if ! sh "$PAYLOAD/lib/patch_advanced.sh" "$cur" "$patched" >> "$LOG" 2>&1; then
        rm -f "$patched"
        ui=failed:patch
        return 0
    fi
    qmllint_bin=$(command -v qmllint 2>/dev/null || true)
    [ -n "$qmllint_bin" ] || qmllint_bin=/usr/bin/qt5/qmllint
    if [ -x "$qmllint_bin" ]; then
        if ! LD_LIBRARY_PATH="/app/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
             "$qmllint_bin" "$patched" >> "$LOG" 2>&1; then
            rm -f "$patched"
            ui=failed:qmllint
            return 0
        fi
    fi
    if ! io_copy "$patched" "$cur"; then
        rm -f "$patched"
        ui=failed:copy
        return 0
    fi
    rm -f "$patched"
    chmod 0644 "$QML_DIR/HomeScreen/AirPlayPage.qml" \
        "$QML_DIR/component/AirPlayTile.qml" 2>/dev/null || true
    rm -rf /root/.cache/AppHomeScreen /root/.cache/qtshadercache \
        /tmp/qmlcache /tmp/qt-qml-cache 2>/dev/null || true
    ui=patched
    restart_home
}

mount -o remount,rw "$USB_DIR" 2>/dev/null || true
log "=== airplay payload start usb=$USB_DIR ==="

[ -d "$PAYLOAD" ] || fail "payload directory missing: $PAYLOAD"
[ -f "$USB_DIR/manifest.md5" ] || fail "manifest.md5 missing"
[ -f "$PAYLOAD/bin/airplay-receiver" ] || fail "airplay-receiver missing"
[ -f "$PAYLOAD/bin/airplay-helper" ] || fail "airplay-helper missing"
[ -f "$PAYLOAD/config/airplay.json.example" ] || fail "config example missing"
[ -f "$PAYLOAD/systemd/airplay-receiver.service" ] || fail "service missing"

if ! ( cd "$USB_DIR" && "$MD5SUM_BIN" -c manifest.md5 ) > "$RW_DIR/manifest-check.log" 2>&1; then
    log "manifest check failed"
    fail "manifest check failed (see /rw_data/airplay/manifest-check.log)"
fi

# The package cannot work without the vendor display and audio pieces. Fail
# before writing anything rather than installing a service that cannot start.
for path in \
    /usr/bin/gst-launch-1.0 \
    /usr/bin/gst-inspect-1.0 \
    /usr/lib/gstreamer-1.0/libgstmfx.so \
    /usr/lib/gstreamer-1.0/libgstlibav.so \
    /usr/lib/gstreamer-1.0/libgstalsa.so \
    /app/lib/libivi-window-manager-api.so.1 \
    /app/lib/libdns_sd.so; do
    [ -e "$VENDOR_ROOT$path" ] || fail "required vendor component missing: $path"
done

free_kb=$(df -Pk /rw_data 2>/dev/null | awk 'NR==2 {print $4}')
if [ -n "$free_kb" ] && [ "$free_kb" -lt 16384 ]; then
    fail "/rw_data has less than 16 MiB free (${free_kb} KiB)"
fi

. "$PAYLOAD/lib/install_io.sh"
io_init || fail "cannot identify root mount"
smack_init

stamp=$(date -u +%Y%m%dT%H%M%SZ 2>/dev/null || echo unknown)
BACKUP="$RW_DIR/backup/$stamp"
io_mkdir "$BACKUP" || fail "cannot create backup directory"
for existing in "$BIN_DIR/airplay-receiver" "$BIN_DIR/airplay-helper" "$SERVICE" "$CONFIG"; do
    [ ! -f "$existing" ] || io_copy "$existing" "$BACKUP/$(basename "$existing")" || \
        fail "cannot back up $existing"
done

if [ "$NO_SYSTEMD" != 1 ] && systemctl >/dev/null 2>&1; then
    systemctl stop airplay-receiver.service >> "$LOG" 2>&1 || true
fi

io_mkdir "$BIN_DIR" || fail "cannot create $BIN_DIR"
io_copy "$PAYLOAD/bin/airplay-receiver" "$BIN_DIR/airplay-receiver" || fail "receiver copy failed"
io_copy "$PAYLOAD/bin/airplay-helper" "$BIN_DIR/airplay-helper" || fail "helper copy failed"
chmod 0755 "$BIN_DIR/airplay-receiver" "$BIN_DIR/airplay-helper" || fail "chmod failed"
set_exec_label "$BIN_DIR/airplay-receiver"
set_exec_label "$BIN_DIR/airplay-helper"

if [ ! -f "$CONFIG" ]; then
    io_copy "$PAYLOAD/config/airplay.json.example" "$CONFIG" || fail "config copy failed"
    chmod 0600 "$CONFIG" 2>/dev/null || true
    log "installed default config (no PIN, ungated/always policy)"
else
    log "preserved existing config: $CONFIG"
fi

io_copy "$PAYLOAD/systemd/airplay-receiver.service" "$SERVICE" || fail "service copy failed"
chmod 0644 "$SERVICE" 2>/dev/null || true

start=skipped:no-systemd
smack_check=unverified
if [ "$NO_SYSTEMD" = 1 ] || ! systemctl >/dev/null 2>&1; then
    log "systemd not used; service not started in this harness"
else
    systemctl daemon-reload >> "$LOG" 2>&1 || fail "systemctl daemon-reload failed"
    systemctl enable airplay-receiver.service >> "$LOG" 2>&1 || fail "systemctl enable failed"
    systemctl restart airplay-receiver.service >> "$LOG" 2>&1 || fail "systemctl restart failed"
    sleep 3
    if ! systemctl is-active --quiet airplay-receiver.service; then
        tail -40 "$RW_DIR/receiver.log" >> "$LOG" 2>/dev/null || true
        fail "airplay-receiver.service is not active (see $RW_DIR/receiver.log)"
    fi
    start=started
    pid=$(pidof airplay-receiver 2>/dev/null | awk '{print $1}')
    if [ -n "$pid" ] && [ -r "/proc/$pid/attr/current" ]; then
        running=$(tr -d '\r\n' < "/proc/$pid/attr/current")
        if [ "$running" = "$SMACK_SELF" ]; then
            smack_check=ok
        else
            smack_check=mismatch
            fail "running receiver label is '$running', expected '$SMACK_SELF'"
        fi
    fi
fi

ui=skipped
restart=not-attempted
install_qml
cfg_port=$(json_number port)
cfg_surface=$(json_number surface_id)
cfg_policy=$(json_string video_policy)
if grep -q '"pin"[[:space:]]*:[[:space:]]*null' "$CONFIG" 2>/dev/null; then
    cfg_pin=none
else
    cfg_pin=$(json_number pin)
    [ -n "$cfg_pin" ] || cfg_pin=unknown
fi

io_restore_root 2>/dev/null || true
result \
    "status=OK" \
    "app=airplay" \
    "ui=$ui" \
    "restart=$restart" \
    "version=$(cat "$PAYLOAD/version" 2>/dev/null || echo unknown)" \
    "binary=$BIN_DIR/airplay-receiver" \
    "helper=$BIN_DIR/airplay-helper" \
    "service=$SERVICE" \
    "start=$start" \
    "smack=$smack_check" \
    "port=${cfg_port:-unknown}" \
    "surface=${cfg_surface:-unknown}" \
    "policy=${cfg_policy:-unknown}" \
    "pin=${cfg_pin:-unknown}" \
    "log=$LOG"
exit 0
