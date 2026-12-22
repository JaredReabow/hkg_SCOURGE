#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128.
# Restore the AirPlay package. Application data, config and logs under
# /rw_data/airplay are preserved unless AIRPLAY_PURGE=1. The QML tile/overlay
# is restored from the installer's backup when one exists.
set -u
PATH="${AIRPLAY_PATH:-/bin:/sbin:/usr/bin:/usr/sbin}"
USB_DIR="${USB_DIR:-/media/usb}"
PAYLOAD="$USB_DIR/payload"
RW_DIR="${AIRPLAY_RW_DIR:-/rw_data/airplay}"
SERVICE="${AIRPLAY_SERVICE:-/etc/systemd/system/airplay-receiver.service}"
OUT="$USB_DIR/run_stuff_result.txt"
LOG="$RW_DIR/restore.log"
PURGE="${AIRPLAY_PURGE:-0}"
UI="${AIRPLAY_UI:-1}"
QML_ROOT="${AIRPLAY_QML_ROOT:-/app/share/AppHomeScreen}"
QML_DIR="$QML_ROOT/qml_eco3.0"
ADV="HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
NO_SYSTEMD="${AIRPLAY_NO_SYSTEMD:-0}"

mkdir -p "$RW_DIR" 2>/dev/null
: > "$LOG" 2>/dev/null
log() { echo "$(date -u 2>/dev/null) $*" >> "$LOG" 2>/dev/null; }
result() {
    {
        echo "AIRPLAY_RESTORE"
        echo "time=$(date -u 2>/dev/null)"
        echo "usb=$USB_DIR"
        echo "$@"
    } > "$OUT" 2>&1
    cp -f "$OUT" "$RW_DIR/result.txt" 2>/dev/null
}
fail() {
    log "FAIL: $*"
    result "status=FAIL" "error=$*"
    exit 1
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
            [ -z "$val" ] || export "$var=$val"
        done
    fi
    command -v dbus-send >/dev/null 2>&1 || { restart=skipped:no-dbus; return 0; }
    dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
        com.lge.avn.applauncher.request.terminate int32:11 >> "$LOG" 2>&1 || true
    sleep 2
    for i in 1 2 3; do
        if dbus-send --session --type=method_call --dest=com.lge.avn.applauncher /Request \
            com.lge.avn.applauncher.request.launch int32:11 \
            string:AppHomeScreen string:/app/bin/AppHomeScreen >> "$LOG" 2>&1; then
            restart=dbus-ok
            return 0
        fi
        sleep 2
    done
    restart=dbus-launch-failed
}

# The restore path executes payload code and writes root files, so it must be
# as gated as the installer: verify the whole payload before sourcing anything
# or removing the working receiver.
MD5SUM_BIN=$(command -v md5sum 2>/dev/null || command -v md5sum.coreutils 2>/dev/null || true)
[ -n "$MD5SUM_BIN" ] || fail "md5sum is missing"
[ -d "$PAYLOAD" ] || fail "payload directory missing: $PAYLOAD"
[ -f "$USB_DIR/manifest.md5" ] || fail "manifest.md5 missing"
if ! ( cd "$USB_DIR" && "$MD5SUM_BIN" -c manifest.md5 ) > "$RW_DIR/restore-manifest-check.log" 2>&1; then
    fail "manifest check failed (see /rw_data/airplay/restore-manifest-check.log)"
fi
[ -f "$PAYLOAD/lib/install_io.sh" ] || fail "install_io helper missing"
. "$PAYLOAD/lib/install_io.sh"
io_init || fail "cannot identify root mount"
trap 'io_restore_root 2>/dev/null || true' EXIT
io_ensure_rw || fail "root filesystem is not writable"

if [ "$NO_SYSTEMD" != 1 ] && systemctl >/dev/null 2>&1; then
    systemctl disable --now airplay-receiver.service >> "$LOG" 2>&1 || true
fi
io_remove "$SERVICE" || fail "cannot remove $SERVICE"
if [ "$NO_SYSTEMD" != 1 ] && systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >> "$LOG" 2>&1 || true
fi
io_remove "$RW_DIR/bin/airplay-receiver" || fail "cannot remove receiver"
io_remove "$RW_DIR/bin/airplay-helper" || fail "cannot remove helper"
rmdir "$RW_DIR/bin" 2>/dev/null || true

qml=skipped
restart=not-attempted
if [ "$UI" = 1 ] && [ -d "$QML_DIR" ]; then
    remove_ui=1
    patched=0
    grep -q 'AIRPLAY_PAYLOAD_260128' "$QML_DIR/$ADV" 2>/dev/null && patched=1
    last=""
    for d in "$RW_DIR"/backup/*/; do
        [ -f "$d/HomeScreen/QHMI_HomeScreenMain_Advanced.qml" ] || continue
        last="$d"
    done
    if [ -n "$last" ]; then
        candidate="$last/HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
        if grep -q 'AIRPLAY_PAYLOAD_260128' "$candidate" 2>/dev/null; then
            log "refusing to restore an AirPlay-patched backup: $candidate"
            qml=not-restored
            [ "$patched" = 0 ] || remove_ui=0
        else
            qmllint_bin=$(command -v qmllint 2>/dev/null || true)
            [ -n "$qmllint_bin" ] || qmllint_bin=/usr/bin/qt5/qmllint
            if [ -x "$qmllint_bin" ] && ! LD_LIBRARY_PATH="/app/lib${LD_LIBRARY_PATH:+:$LD_LIBRARY_PATH}" \
                "$qmllint_bin" "$candidate" >> "$LOG" 2>&1; then
                log "backup QML failed qmllint: $candidate"
                qml=not-restored
                [ "$patched" = 0 ] || remove_ui=0
            elif io_copy "$candidate" "$QML_DIR/$ADV"; then
                qml=restored
            else
                qml=not-restored
                [ "$patched" = 0 ] || remove_ui=0
            fi
        fi
    else
        qml=not-restored
        [ "$patched" = 0 ] || remove_ui=0
    fi
    if [ "$remove_ui" = 1 ]; then
        io_remove "$QML_DIR/HomeScreen/AirPlayPage.qml" || fail "cannot remove AirPlayPage"
        io_remove "$QML_DIR/component/AirPlayTile.qml" || fail "cannot remove AirPlayTile"
        io_remove "$QML_ROOT/airplay/airplay_icon_n.png" || true
        io_remove "$QML_ROOT/airplay/airplay_icon_d.png" || true
        rmdir "$QML_ROOT/airplay" 2>/dev/null || true
        rm -rf /root/.cache/AppHomeScreen /root/.cache/qtshadercache \
            /tmp/qmlcache /tmp/qt-qml-cache 2>/dev/null || true
        restart_home
    else
        log "leaving AirPlay UI files in place: no safe pre-patch backup"
    fi
fi

if [ "$UI" = 1 ]; then
    :
else
    qml=skipped:disabled
fi

data=preserved
[ "$PURGE" = 1 ] && data=purged
result "status=OK" "restore=removed" "data=$data" "qml=$qml" "restart=$restart"
if [ "$PURGE" = 1 ]; then
    rm -rf "$RW_DIR"
fi
exit 0
