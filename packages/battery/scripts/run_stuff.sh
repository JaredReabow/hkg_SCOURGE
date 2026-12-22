#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# BATTERY_PAYLOAD_REV=1
# Battery preconditioning app for Ioniq 5 Gen5W (260128).
#
# Put this file, payload/, backup/, backup_current/ and manifest.md5 at the
# ROOT of a FAT/exFAT USB stick. The initial-root failsafe runs it as root
# within ~8 s of a content change.
#
# Installs:
#   /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml
#   /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/BatteryPage.qml
#   /app/share/AppHomeScreen/qml_eco3.0/component/BatterySwitch.qml
#   /app/share/AppHomeScreen/qml_eco3.0/component/BatteryTile.qml
#   /app/share/AppHomeScreen/battery/{battery_icon_n,battery_icon_d}.png
#   /rw_data/battery/battery_daemon
#   /rw_data/battery/power-telemetryd
#   /etc/systemd/system/battery-daemon.service
#   /etc/systemd/system/power-telemetryd.service
#
# It backs up the current Advanced QML to /rw_data/battery/backup/<timestamp>/
# and to the USB backup_current/. It does not flash firmware and does not touch
# the updater, bootloader, or partitions.
set -u
PATH="${BATTERY_PATH:-/bin:/sbin:/usr/bin:/usr/sbin}"
USB_DIR="${USB_DIR:-/media/usb}"
PAYLOAD="$USB_DIR/payload"
BACKUP="$USB_DIR/backup"
QML_ROOT="${BATTERY_QML_ROOT:-/app/share/AppHomeScreen}"
QML_DIR="$QML_ROOT/qml_eco3.0"
ASSET_DIR="$QML_ROOT/battery"
RW_DIR="${BATTERY_RW_DIR:-/rw_data/battery}"
LOG="$RW_DIR/install.log"
OUT="$USB_DIR/run_stuff_result.txt"
SERVICE="${BATTERY_SERVICE:-/etc/systemd/system/battery-daemon.service}"
POWER_SERVICE="${BATTERY_POWER_SERVICE:-/etc/systemd/system/power-telemetryd.service}"
# The daemon and its helpers are stamped with this exact label.  On the car
# this is read from the installer's own /proc/self/attr/current ("_" in the
# normal initial-root/USB flow); BATTERY_SMACK_SELF is a test-only override.
SMACK_SELF="${BATTERY_SMACK_SELF:-}"

ADV="HomeScreen/QHMI_HomeScreenMain_Advanced.qml"
NEW_FILES="HomeScreen/BatteryPage.qml
component/BatterySwitch.qml
component/BatteryTile.qml"

mkdir -p "$RW_DIR" 2>/dev/null
mkdir -p "$RW_DIR/backup" 2>/dev/null
: > "$LOG" 2>/dev/null

log() {
    echo "$(date -u 2>/dev/null) $*" >> "$LOG" 2>/dev/null
}

# Only the legacy copies this installer places under $RW_DIR belong to this
# lane.  A managed package daemon under /app/share/scourge/packages must never
# be mistaken for a stale legacy process or signalled by this script.
legacy_exe() {
    _pid=$1
    _name=$2
    _exe=$(readlink "/proc/$_pid/exe" 2>/dev/null || true)
    case "$_exe" in
        "$RW_DIR/$_name"|"$RW_DIR/$_name (deleted)") return 0 ;;
    esac
    return 1
}

legacy_running() {
    _name=$1
    for _p in /proc/[0-9]*; do
        if legacy_exe "${_p#/proc/}" "$_name"; then
            return 0
        fi
    done
    return 1
}

result() {
    {
        echo "BATTERY_PAYLOAD"
        echo "time=$(date -u 2>/dev/null)"
        echo "usb=$USB_DIR"
        echo "qml_dir=$QML_DIR"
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

# The privileged side of the app runs in the installer's own SMACK context.
# This is not best-effort: a failed label would silently leave the daemon
# (and every dbus helper it forks) unable to reach App::micommanager.
smack_init() {
    if [ -n "${BATTERY_SMACK_SELF:-}" ]; then
        SMACK_SELF=$BATTERY_SMACK_SELF
        log "SMACK: using override label '$SMACK_SELF'"
        return 0
    fi
    grep -q ' smackfs ' /proc/mounts 2>/dev/null || fail "smackfs is not mounted (SMACK is required)"
    SMACK_SELF=$(cat /proc/self/attr/current 2>/dev/null | tr -d '\r\n')
    [ -n "$SMACK_SELF" ] || fail "cannot read /proc/self/attr/current"
    log "SMACK: installer label '$SMACK_SELF'"
}

set_exec_label() {
    _bin=$1
    command -v chsmack >/dev/null 2>&1 || fail "chsmack missing (SMACK is required)"
    chsmack -e "$SMACK_SELF" "$_bin" >> "$LOG" 2>&1 || fail "exec label failed: $_bin"
    _actual=$(getfattr -n security.SMACK64EXEC --only-values "$_bin" 2>/dev/null || true)
    if [ -z "$_actual" ]; then
        log "WARNING: cannot read back SMACK64EXEC for $_bin; inherited process label must be verified"
    elif [ "$_actual" != "$SMACK_SELF" ]; then
        fail "exec label readback failed: $_bin (expected '$SMACK_SELF', got '$_actual')"
    fi
    log "exec label readback: $_bin = ${_actual:-unverified}"
}

# Copy a QML file with verified, retried bytes (see install_io.sh io_copy).
# A reinstall can meet an old file created by a previous payload with a
# different label; io_copy keeps the destination inode (and its SMACK
# attributes) and never unlinks to force a retry.
copy_qml_file() {
    io_copy "$1" "$2"
}

mount -o remount,rw "$USB_DIR" 2>/dev/null || true

log "=== battery payload start usb=$USB_DIR ==="
smack_init

[ -d "$PAYLOAD" ] || fail "payload directory missing: $PAYLOAD"
[ -d "$BACKUP" ] || fail "backup directory missing: $BACKUP"
[ -f "$USB_DIR/manifest.md5" ] || fail "manifest.md5 missing"
[ -d "$QML_DIR" ] || fail "expected QML directory missing: $QML_DIR (not qml_eco3.0?)"

if ! ( cd "$USB_DIR" && md5sum -c manifest.md5 ) > "$RW_DIR/manifest-check.log" 2>&1; then
    log "manifest check failed"
    fail "manifest check failed (see /rw_data/battery/manifest-check.log)"
fi
log "manifest OK"

# Manager-owned units belong to the package-manager lane: a unit that
# references /app/share/scourge/packages is fenced off (docs/30).  Refuse
# the install rather than clobber such a unit with the legacy one.
for unit in "$SERVICE" "$POWER_SERVICE"; do
    if [ -f "$unit" ] && grep -q '/app/share/scourge/packages/' "$unit" 2>/dev/null; then
        fail "manager-owned unit preserved: $unit (use scourge-pkg, not the legacy USB installer)"
    fi
done

# Pick the Advanced variant that matches what is on the car.
cur="$QML_DIR/$ADV"
ref="$BACKUP/AppHomeScreen/qml_eco3.0/$ADV"
[ -f "$cur" ] || fail "target file missing: $cur"
cur_md5=$(md5sum "$cur" | cut -d' ' -f1)
ref_md5=$(md5sum "$ref" | cut -d' ' -f1)

variant=plain
already=0
hello_mismatch=0
if grep -q 'BATTERY_PAYLOAD_260128' "$cur" 2>/dev/null; then
    already=1
    if grep -q 'HELLO_PAYLOAD_260128' "$cur" 2>/dev/null && \
       grep -q 'WIFI_PAYLOAD_260128' "$cur" 2>/dev/null; then
        variant=hello_wifi
    elif grep -q 'WIFI_PAYLOAD_260128' "$cur" 2>/dev/null; then
        variant=wifi
    elif grep -q 'HELLO_PAYLOAD_260128' "$cur" 2>/dev/null; then
        variant=hello
    fi
elif grep -q 'WIFI_PAYLOAD_260128' "$cur" 2>/dev/null; then
    if grep -q 'HELLO_PAYLOAD_260128' "$cur" 2>/dev/null; then
        variant=hello_wifi
    else
        variant=wifi
    fi
elif grep -q 'HELLO_PAYLOAD_260128' "$cur" 2>/dev/null; then
    variant=hello
elif [ "$cur_md5" = "$ref_md5" ]; then
    variant=plain
else
    fail "unknown QML version for $ADV (current=$cur_md5 ref=$ref_md5)"
fi
# The Hello base check only means something on a FIRST install over a
# Hello-patched file.  On reinstall the current file is battery+hello patched
# and can never match the pre-battery base, so the warning would fire on
# every reinstall.
if [ "$variant" = "hello" ] && [ "$already" = 0 ]; then
    hello_base_md5=$(cat "$PAYLOAD/hello_base.md5" 2>/dev/null | cut -d' ' -f1)
    if [ -n "$hello_base_md5" ] && [ "$cur_md5" != "$hello_base_md5" ]; then
        hello_mismatch=1
        log "WARNING: Hello QML differs from the known artifact; installing anyway"
    fi
fi
log "variant=$variant already_patched=$already hello_mismatch=$hello_mismatch"

# Back up the file we are about to replace (original or Hello-patched).
STAMP=$(date -u +%Y%m%dT%H%M%SZ 2>/dev/null)
[ -n "$STAMP" ] || STAMP=manual
BACKUP_HU="$RW_DIR/backup/$STAMP"
mkdir -p "$BACKUP_HU/HomeScreen" 2>/dev/null || fail "cannot create $BACKUP_HU"
cp -f "$cur" "$BACKUP_HU/$ADV" || fail "backup failed: $ADV"
# Keep the first pre-install file as the restore point. On reinstall, the
# current file is already patched, so do not repoint latest/backup_current.
if [ "$already" = 0 ]; then
    ln -sfn "$BACKUP_HU" "$RW_DIR/backup/latest" 2>/dev/null || true
    mkdir -p "$USB_DIR/backup_current/AppHomeScreen/qml_eco3.0/HomeScreen" 2>/dev/null || true
    cp -f "$cur" "$USB_DIR/backup_current/AppHomeScreen/qml_eco3.0/$ADV" 2>/dev/null || true
fi
log "HU backup: $BACKUP_HU"

# Remount the rootfs rw while installing.
. "$PAYLOAD/lib/install_io.sh"
io_init || fail "cannot identify root mount"
trap 'io_restore_root || true' EXIT
trap 'exit 130' INT
trap 'exit 143' TERM HUP
io_settle_root || fail "root filesystem is not stably writable"

# Assets.
for f in "$PAYLOAD/assets/battery/"*; do
    [ -f "$f" ] || continue
    io_asset "$f" "$ASSET_DIR/$(basename "$f")"
done
chmod 644 "$ASSET_DIR/"* 2>/dev/null || true

# Daemon.  Remove the old file first: cp -f onto an existing inode keeps its
# extended attributes, including a stale SMACK64EXEC from an older install.
mkdir -p "$RW_DIR" 2>/dev/null || fail "cannot create $RW_DIR"
rm -f "$RW_DIR/battery_daemon" 2>/dev/null || true
cp -f "$PAYLOAD/bin/battery_daemon" "$RW_DIR/battery_daemon" || fail "daemon copy failed"
chmod 755 "$RW_DIR/battery_daemon" 2>/dev/null || true
chown root:root "$RW_DIR/battery_daemon" 2>/dev/null || true
set_exec_label "$RW_DIR/battery_daemon"

# Passive CAN/GPS reader.  Battery 2.0 consumes its feed, so the legacy USB
# payload carries both daemons and starts power-telemetryd first.
rm -f "$RW_DIR/power-telemetryd" 2>/dev/null || true
cp -f "$PAYLOAD/bin/power-telemetryd" "$RW_DIR/power-telemetryd" || fail "power-telemetryd copy failed"
chmod 755 "$RW_DIR/power-telemetryd" 2>/dev/null || true
chown root:root "$RW_DIR/power-telemetryd" 2>/dev/null || true
set_exec_label "$RW_DIR/power-telemetryd"

# Micom helper.  The vendor micom only accepts CAN sends from a small set of
# process names (AppHomeScreen, TmsRemoteApp, micommanager_userspace,
# CANService); see docs/MICOM_WHITELIST.md.  The vendor dbus-send binary is
# copied under the whitelisted name, and a tiny wrapper keeps it alive for
# the micom's /proc/<pid>/exe check.
HELPER_DIR="$RW_DIR/bin"
mkdir -p "$HELPER_DIR" 2>/dev/null || fail "cannot create $HELPER_DIR"
_src=$(command -v dbus-send 2>/dev/null || true)
[ -n "$_src" ] && [ -x "$_src" ] || fail "helper not found: dbus-send"
rm -f "$HELPER_DIR/CANService" 2>/dev/null || true
cp -f "$_src" "$HELPER_DIR/CANService" || fail "helper copy failed: CANService"
chmod 755 "$HELPER_DIR/CANService" 2>/dev/null || true
chown root:root "$HELPER_DIR/CANService" 2>/dev/null || true
set_exec_label "$HELPER_DIR/CANService"

cat > "$HELPER_DIR/micom-send" <<EOF
#!/bin/sh
# Micom CAN-send helper. The vendor service whitelists the sender's
# executable basename (CANService); see docs/MICOM_WHITELIST.md.
#   micom-send <array>                        raw SetCANMicomRecv (legacy)
#   micom-send raw <array>                    explicit raw form
#   micom-send fixed <idhi> <idlo> <start> <size> <data>
#                                             SetCANFixedMicomRecv
# --print-reply keeps this process alive while the micom resolves
# /proc/<pid>/exe. A missing reply is normal (factory senders use
# no-reply) and still counts as queued. A real transport error (unknown
# service/method, access denied) exits non-zero so callers can tell
# "frame queued" from "the micom was never reached".
send() {
    method=\$1
    shift
    out=\$("$HELPER_DIR/CANService" --system --type=method_call --print-reply \\
        --reply-timeout=500 --dest=com.lge.car.micom /Can \\
        "\$method" "\$@" 2>&1)
    rc=\$?
    [ \$rc -eq 0 ] && exit 0
    case "\$out" in
        *NoReply*|*"Did not receive a reply"*) exit 0 ;;
    esac
    printf '%s\n' "\$out" >&2
    exit \$rc
}
case "\$1" in
fixed)
    send com.lge.car.micom.can.SetCANFixedMicomRecv \\
        "array:byte:\$2,\$3" "int32:\$4" "int32:\$5" "int32:\$6"
    ;;
raw)
    shift
    ;;
esac
send com.lge.car.micom.can.SetCANMicomRecv "\$1"
EOF
chmod 755 "$HELPER_DIR/micom-send" 2>/dev/null || true
chown root:root "$HELPER_DIR/micom-send" 2>/dev/null || true
set_exec_label "$HELPER_DIR/micom-send"

# Session-bus Home/Star monitor.  This is not a micom sender and is not
# subject to the whitelist.
_src=$(command -v dbus-monitor 2>/dev/null || true)
[ -n "$_src" ] && [ -x "$_src" ] || fail "helper not found: dbus-monitor"
rm -f "$HELPER_DIR/dbus-monitor" 2>/dev/null || true
cp -f "$_src" "$HELPER_DIR/dbus-monitor" || fail "helper copy failed: dbus-monitor"
chmod 755 "$HELPER_DIR/dbus-monitor" 2>/dev/null || true
chown root:root "$HELPER_DIR/dbus-monitor" 2>/dev/null || true
set_exec_label "$HELPER_DIR/dbus-monitor"
# Remove the old dbus-send copy; the daemon no longer uses it for micom.
rm -f "$HELPER_DIR/dbus-send" 2>/dev/null || true

# Expected label for the daemon's self-check, and fresh runtime files so an
# old labeled status/log cannot block the new process or the QML file path.
printf '%s\n' "$SMACK_SELF" > "$RW_DIR/smack_expected" || fail "cannot write smack_expected"
chmod 644 "$RW_DIR/smack_expected" 2>/dev/null || true
chown root:root "$RW_DIR/smack_expected" 2>/dev/null || true
rm -f "$RW_DIR/status.json" "$RW_DIR/daemon.log" 2>/dev/null || true

# systemd units.
io_copy "$PAYLOAD/systemd/battery-daemon.service" "$SERVICE" || fail "service copy failed"
chmod 644 "$SERVICE" 2>/dev/null || true
chown root:root "$SERVICE" 2>/dev/null || true
io_copy "$PAYLOAD/systemd/power-telemetryd.service" "$POWER_SERVICE" || fail "power service copy failed"
chmod 644 "$POWER_SERVICE" 2>/dev/null || true
chown root:root "$POWER_SERVICE" 2>/dev/null || true

# QML.
installed=""
src="$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/$ADV"
adv_base="${ADV%.qml}"
case "$variant" in
    hello)
        src="$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/${adv_base}.hello.qml"
        ;;
    wifi)
        src="$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/${adv_base}.wifi.qml"
        ;;
    hello_wifi)
        src="$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/${adv_base}.hello_wifi.qml"
        ;;
esac
[ -f "$src" ] || fail "payload variant missing: $src"
label=$(getfattr -n security.SMACK64 --only-values "$cur" 2>/dev/null || true)
copy_qml_file "$src" "$cur" "$ADV" || fail "copy failed: $ADV (see $LOG)"
chmod 644 "$cur" 2>/dev/null || true
chown root:root "$cur" 2>/dev/null || true
[ -n "$label" ] && setfattr -n security.SMACK64 -v "$label" "$cur" 2>/dev/null || true
installed="$installed $ADV($variant)"

for f in $NEW_FILES; do
    src="$PAYLOAD/qml/AppHomeScreen/qml_eco3.0/$f"
    dst="$QML_DIR/$f"
    [ -f "$src" ] || fail "payload file missing: $src"
    mkdir -p "$QML_DIR/$(dirname "$f")" 2>/dev/null || fail "cannot create dir for $f"
    copy_qml_file "$src" "$dst" "$f" || fail "copy failed: $f (see $LOG)"
    chmod 644 "$dst" 2>/dev/null || true
    chown root:root "$dst" 2>/dev/null || true
    installed="$installed $f"
done
log "installed:$installed"

# Clear QML caches.
rm -rf /root/.cache/qtshadercache 2>/dev/null || true
rm -rf /root/.cache/AppHomeScreen 2>/dev/null || true
rm -rf /tmp/qmlcache 2>/dev/null || true
rm -rf /tmp/qt-qml-cache 2>/dev/null || true

sync

# Start the daemons now and enable them for future boots. This must happen
# while / is still rw because `systemctl enable` writes wants symlinks.
# power-telemetryd starts first so battery_daemon can connect to its feed.
power_status="not-started"
daemon_status="not-started"
if command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >> "$LOG" 2>&1 || true
    if systemctl enable power-telemetryd.service >> "$LOG" 2>&1; then
        if systemctl restart power-telemetryd.service >> "$LOG" 2>&1; then
            power_status="systemd-ok"
        else
            power_status="systemd-restart-failed"
        fi
    else
        power_status="systemd-enable-failed"
    fi
    if systemctl enable battery-daemon.service >> "$LOG" 2>&1; then
        if systemctl restart battery-daemon.service >> "$LOG" 2>&1; then
            daemon_status="systemd-ok"
        else
            daemon_status="systemd-restart-failed"
        fi
    else
        daemon_status="systemd-enable-failed"
    fi
fi
if [ "$power_status" != "systemd-ok" ]; then
    # Fallback: run power-telemetryd detached (no file logger by design).
    if [ -x "$RW_DIR/power-telemetryd" ]; then
        if ! legacy_running power-telemetryd; then
            ( "$RW_DIR/power-telemetryd" --iface can0 --aux-iface can1 --port 8098 \
                --socket /run/power-telemetry/feed.sock \
                --micom-bin "$RW_DIR/bin/CANService" \
                --dbus-monitor "$RW_DIR/bin/dbus-monitor" \
                --session-bus-file /tmp/session_appmgr >/dev/null 2>&1 & ) 2>/dev/null || true
            sleep 1
        fi
        if legacy_running power-telemetryd; then
            power_status="$power_status+manual"
        fi
    fi
fi
if [ "$daemon_status" != "systemd-ok" ]; then
    # Fallback: run battery_daemon detached.
    if [ -x "$RW_DIR/battery_daemon" ]; then
        if ! legacy_running battery_daemon; then
            ( "$RW_DIR/battery_daemon" --feed-socket /run/power-telemetry/feed.sock --port 8088 \
                --status-file "$RW_DIR/status.json" \
                --micom-send "$RW_DIR/bin/micom-send" --micom-bin "$RW_DIR/bin/CANService" \
                --dbus-monitor "$RW_DIR/bin/dbus-monitor" \
                >> "$RW_DIR/daemon.log" 2>&1 & ) 2>/dev/null || true
            sleep 1
        fi
        if legacy_running battery_daemon; then
            daemon_status="$daemon_status+manual"
        fi
    fi
fi

# Freshness check: a failed systemctl restart used to leave the OLD daemon
# running (new UI, old logic).  Verify the RUNNING binary matches the payload
# and force a restart if it does not.
payload_daemon_md5=$(md5sum "$PAYLOAD/bin/battery_daemon" 2>/dev/null | cut -d' ' -f1)
daemon_fresh=unknown
daemon_check_fresh() {
    _found=no-daemon
    for p in /proc/[0-9]*; do
        if legacy_exe "${p#/proc/}" battery_daemon; then
            _run_md5=$(md5sum "$p/exe" 2>/dev/null | cut -d' ' -f1)
            if [ "$_run_md5" != "$payload_daemon_md5" ]; then
                _found=stale
            else
                _found=yes
            fi
        fi
    done
    echo "$_found"
}
if [ -n "$payload_daemon_md5" ] && command -v md5sum >/dev/null 2>&1; then
    daemon_fresh=$(daemon_check_fresh)
    if [ "$daemon_fresh" = "stale" ]; then
        log "running daemon is stale; forcing restart"
        for p in /proc/[0-9]*; do
            if legacy_exe "${p#/proc/}" battery_daemon; then
                kill -TERM "${p#/proc/}" 2>/dev/null || true
            fi
        done
        sleep 1
        if command -v systemctl >/dev/null 2>&1; then
            systemctl restart battery-daemon.service >> "$LOG" 2>&1 || true
        fi
        if ! legacy_running battery_daemon && [ -x "$RW_DIR/battery_daemon" ]; then
            ( "$RW_DIR/battery_daemon" --feed-socket /run/power-telemetry/feed.sock --port 8088 \
                --status-file "$RW_DIR/status.json" \
                --micom-send "$RW_DIR/bin/micom-send" --micom-bin "$RW_DIR/bin/CANService" \
                --dbus-monitor "$RW_DIR/bin/dbus-monitor" \
                >> "$RW_DIR/daemon.log" 2>&1 & ) 2>/dev/null || true
            sleep 1
        fi
        daemon_fresh=$(daemon_check_fresh)
        if [ "$daemon_fresh" = "stale" ]; then
            daemon_status="$daemon_status STALE-DAEMON-RUNNING"
        fi
    fi
fi
log "daemon=$daemon_status fresh=$daemon_fresh power_telemetry=$power_status"

payload_power_md5=$(md5sum "$PAYLOAD/bin/power-telemetryd" 2>/dev/null | cut -d' ' -f1)
power_fresh=unknown
power_check_fresh() {
    _pfound=no-daemon
    for p in /proc/[0-9]*; do
        if legacy_exe "${p#/proc/}" power-telemetryd; then
            _run_md5=$(md5sum "$p/exe" 2>/dev/null | cut -d' ' -f1)
            if [ "$_run_md5" != "$payload_power_md5" ]; then
                _pfound=stale
            else
                _pfound=yes
            fi
        fi
    done
    echo "$_pfound"
}
if [ -n "$payload_power_md5" ] && command -v md5sum >/dev/null 2>&1; then
    power_fresh=$(power_check_fresh)
    if [ "$power_fresh" = "stale" ]; then
        log "running power-telemetryd is stale; forcing restart"
        for p in /proc/[0-9]*; do
            if legacy_exe "${p#/proc/}" power-telemetryd; then
                kill -TERM "${p#/proc/}" 2>/dev/null || true
            fi
        done
        sleep 1
        if command -v systemctl >/dev/null 2>&1; then
            systemctl restart power-telemetryd.service >> "$LOG" 2>&1 || true
        fi
        if ! legacy_running power-telemetryd && [ -x "$RW_DIR/power-telemetryd" ]; then
            ( "$RW_DIR/power-telemetryd" --iface can0 --aux-iface can1 --port 8098 \
                --socket /run/power-telemetry/feed.sock \
                --micom-bin "$RW_DIR/bin/CANService" \
                --dbus-monitor "$RW_DIR/bin/dbus-monitor" \
                --session-bus-file /tmp/session_appmgr >/dev/null 2>&1 & ) 2>/dev/null || true
            sleep 1
        fi
        power_fresh=$(power_check_fresh)
        if [ "$power_fresh" = "stale" ]; then
            power_status="$power_status STALE-DAEMON-RUNNING"
        fi
    fi
fi
log "power_telemetry=$power_status fresh=$power_fresh"

# Prove the process actually runs in the installer's context.  The file label
# gate above already guarantees the exec transition; this catches a systemd /
# shell path that bypassed it.  BATTERY_DAEMON_SMACK is a test-only override.
daemon_smack="${BATTERY_DAEMON_SMACK:-}"
if [ -z "$daemon_smack" ]; then
    for p in /proc/[0-9]*; do
        if legacy_exe "${p#/proc/}" battery_daemon; then
            daemon_smack=$(cat "$p/attr/current" 2>/dev/null | tr -d '\r\n')
            break
        fi
    done
fi
smack_check=unknown
if [ -n "$daemon_smack" ]; then
    if [ "$daemon_smack" = "$SMACK_SELF" ]; then
        smack_check=ok
    else
        smack_check=mismatch
        log "SMACK MISMATCH: daemon='$daemon_smack' expected='$SMACK_SELF'"
    fi
fi
log "smack self=$SMACK_SELF daemon=${daemon_smack:-none} check=$smack_check"

io_restore_root || fail "cannot restore root mount state"

# Restart AppHomeScreen through AppLauncher (app id 11).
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
        if [ -n "$val" ]; then
            export "$var=$val"
        fi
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
else
    restart="dbus-send-missing"
fi

if [ "$restart" != "dbus-ok" ]; then
    for p in /proc/[0-9]*; do
        [ -r "$p/comm" ] || continue
        if [ "$(cat "$p/comm" 2>/dev/null)" = "AppHomeScreen" ]; then
            kill -TERM "${p#/proc/}" 2>/dev/null || true
        fi
    done
    restart="$restart (reboot required if UI does not return)"
fi

log "restart=$restart"
sync

final_status=OK
[ "$smack_check" = "mismatch" ] && final_status=FAIL
# Required start failures: a daemon systemd could not enable or restart is a
# failed install even when the detached fallback runs it, because the unit
# will not come back on the next boot.  With no systemctl at all, only a
# fallback-confirmed process ("not-started+manual") passes.
case "$daemon_status" in
    *failed*|*STALE-DAEMON-RUNNING*|not-started) final_status=FAIL ;;
esac
case "$power_status" in
    *failed*|*STALE-DAEMON-RUNNING*|not-started) final_status=FAIL ;;
esac
# Require a fresh running process for both required daemons: systemd
# returning zero without a live payload-matched process is not success.
[ "$daemon_fresh" = "yes" ] || final_status=FAIL
[ "$power_fresh" = "yes" ] || final_status=FAIL
# Required UI failure: AppHomeScreen must relaunch onto the new QML.
[ "$restart" = "dbus-ok" ] || final_status=FAIL
result "status=$final_status" "already_patched=$already" "variant=$variant" \
       "hello_mismatch=$hello_mismatch" \
       "backup=$BACKUP_HU" "installed=$installed" "daemon=$daemon_status" \
       "daemon_fresh=$daemon_fresh" "power_telemetry=$power_status" \
       "power_telemetry_fresh=$power_fresh" \
       "daemon_smack=${daemon_smack:-none}" \
       "smack_check=$smack_check" "micom=CANService" \
       "restart=$restart" "asset_warnings=$ASSET_WARNINGS" "log=$LOG"
log "=== battery payload done ==="
[ "$final_status" = "OK" ] || exit 1
exit 0
