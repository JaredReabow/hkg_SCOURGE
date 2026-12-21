#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).

# Mode V guest runner for the seven persistent Tweaks debloat plugins.
# Drives the live tweaks-core loopback control API through bash /dev/tcp,
# verifies default-active apply, systemd 225 merged properties, exact
# toggle-off restores, toggle-on reapply and uninstall cleanup.
set -u
exec >/dev/console 2>&1
export PATH=/bin:/sbin:/usr/bin:/usr/sbin

ORIG=/opt/debloat-vm/orig
LIST=/opt/debloat-vm/orig-files
PORT=8091
fail_count=0

fail() {
    echo "DEBLOAT_VM_FAIL $*"
    for f in /log_data/debloat-*.log; do
        [ -f "$f" ] || continue
        echo "=== DEBLOAT_LOG $f"
        cat "$f"
    done
    echo "DEBLOAT_VM_DONE"
    exit 1
}
pass() { echo "DEBLOAT_VM_CHECK $1 PASS"; }

http() {
    method=$1
    urlpath=$2
    exec 4<>/dev/tcp/127.0.0.1/$PORT 2>/dev/null || return 1
    printf '%s %s HTTP/1.0\r\nHost: 127.0.0.1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n' \
        "$method" "$urlpath" >&4
    resp=$(cat <&4)
    exec 4<&- 4>&- 2>/dev/null || true
    HTTP_STATUS=$(printf '%s\n' "$resp" | head -1 | awk '{print $2}')
    printf '%s\n' "$HTTP_STATUS" > /tmp/debloat-http-status
    HTTP_BODY=$(printf '%s\n' "$resp" | awk 'seen {print} {sub(/\r$/, "")} $0 == "" {seen=1}')
    printf '%s\n' "$HTTP_BODY"
}

json_value() {
    printf '%s\n' "$1" | sed -n 's/.*"value":\([a-z]*\).*/\1/p' | head -1
}
json_rev() {
    printf '%s\n' "$1" | sed -n 's/.*"state_revision":"\([^"]*\)".*/\1/p' | head -1
}
json_ok() {
    printf '%s\n' "$1" | grep -q '"ok":true'
}

restore_check() {
    bad=0
    while IFS= read -r rel; do
        [ -n "$rel" ] || continue
        dst="$ORIG$rel"
        [ -f "$dst" ] || { fail "missing original snapshot $rel"; }
        if ! cmp -s "$dst" "$rel"; then
            echo "DEBLOAT_VM_DIFF bytes $rel"
            bad=1
        fi
        want_mode=$(cat "$dst.mode" 2>/dev/null || true)
        got_mode=$(stat -c '%a' "$rel" 2>/dev/null || true)
        if [ "$want_mode" != "$got_mode" ]; then
            echo "DEBLOAT_VM_DIFF mode $rel want=$want_mode got=$got_mode"
            bad=1
        fi
        want_x=$(cat "$dst.xattr" 2>/dev/null || true)
        got_x=$(getfattr --absolute-names --dump -m- "$rel" 2>/dev/null | tail -n +2 || true)
        if [ "$want_x" != "$got_x" ]; then
            echo "DEBLOAT_VM_DIFF xattr $rel want=[$want_x] got=[$got_x]"
            bad=1
        fi
    done < "$LIST"
    [ "$bad" = 0 ]
}

check_applied() {
    stage=$1
    grep -q 'SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER' /app/bin/AppLauncher.sh \
        || fail "$stage: AppLauncher wrapper missing"
    ! grep -q 'QV4_FORCE_INTERPRETER=1' /app/bin/AppLauncher.sh \
        || fail "$stage: interpreter forcing still exported"
    grep -q 'QV4_MM_MAX_CHUNK_SIZE=16384' /app/bin/AppLauncher.sh \
        || fail "$stage: heap env lost"
    [ -s /rw_data/applaunch-config.json ] || fail "$stage: applaunch config missing"
    SCOURGE_APPLAUNCHER_BIN=/bin/sleep SCOURGE_APPLAUNCHER_ARGS=1 \
        /app/bin/AppLauncher.sh >/dev/null 2>&1 \
        || fail "$stage: installed AppLauncher wrapper did not execute"
    grep -q 'ContextLogLevel = 2' /rw_data/dlt/dlt.conf || fail "$stage: DLT context level"
    grep -q 'ForceContextLogLevelAndTraceStatus = 1' /rw_data/dlt/dlt.conf || fail "$stage: DLT force trace"
    grep -q 'LoggingMode = 0' /rw_data/dlt/dlt.conf || fail "$stage: DLT logging mode"
    grep -q 'OtherKey = keep-this-line' /rw_data/dlt/dlt.conf || fail "$stage: DLT unrelated key lost"
    grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml || fail "$stage: main QML marker"
    grep -q 'displayMarginBeginning: 0' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml || fail "$stage: QML margin"
    grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Screen_HomeScreen_Widget_Advanced.qml || fail "$stage: widget QML marker"
    [ "$(grep -c 'asynchronous: true' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Screen_HomeScreen_Widget_Advanced.qml)" = 4 ] || fail "$stage: widget async count"
    grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml || fail "$stage: ioniqapp QML marker"
    grep -q 'interval: 50' /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm.qml || fail "$stage: confirm cadence"
    grep -q 'interval: 50' /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm_Profile.qml || fail "$stage: confirm profile cadence"
    for rel in \
        /app/plugins/CCSSportsWidget/CCSSportsWidget.pluginspec \
        /app/plugins/DriverTalkWidget/DriverTalkWidget.pluginspec \
        /app/plugins/PHEVVehicleOSDWidget/PHEVVehicleOSDWidget.pluginspec \
        /app/plugins/WorldCupWidget/WorldCupWidget.pluginspec \
        /app/plugins/OlympicsWidget/OlympicsWidget.pluginspec \
        /app/plugins/NModeAwWidget/NModeAwWidget.pluginspec; do
        [ ! -s "$rel" ] || fail "$stage: plugin spec not trimmed $rel"
    done
    grep -q 'tweaks-debloat-smack-cache/bin/smack-cache.sh' \
        /etc/systemd/system/smack-setup.service.d/zz-scourge-smack-cache.conf \
        || fail "$stage: smack cache drop-in"
    for unit in busybox-syslog.service busybox-klogd.service MediaBrowser.service; do
        [ -f "/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf" ] || fail "$stage: ui gate drop-in $unit"
    done
    for unit in dbus.service pas-daemon.service dbus-com.lge.car.micom.service Dbuslaunch.service ApplicationLauncher.service dlt.service dlt-system.service; do
        f="/etc/systemd/system/$unit.d/zz-scourge-systemd-tune.conf"
        [ -f "$f" ] || fail "$stage: systemd tune drop-in $unit"
        if grep -q 'DefaultDependencies' "$f"; then fail "$stage: unsafe defaults override $unit"; fi
    done
    grep -q '^Nice=-10$' /etc/systemd/system/dbus.service.d/zz-scourge-systemd-tune.conf || fail "$stage: dbus priority tune"
    grep -q '^Nice=15$' /etc/systemd/system/dlt.service.d/zz-scourge-systemd-tune.conf || fail "$stage: dlt priority tune"
    for unit in carplay_iAP2.service carplay_mdnsd.service connman.service usb-automount.service AudioManager.service iptables-manager.service mof.service auditd.service CryptoService.service mediamanager.service vbtd.service credman.service nua.service sinon.service watchdogd.service; do
        [ ! -e "/etc/systemd/system/$unit.d/zz-scourge-systemd-tune.conf" ] || fail "$stage: critical unit tuned $unit"
        [ ! -e "/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf" ] || fail "$stage: critical unit gated $unit"
    done
    for gen in systemd-dbus1-generator systemd-debug-generator systemd-gpt-auto-generator systemd-hibernate-resume-generator systemd-rc-local-generator systemd-system-update-generator; do
        f="/lib/systemd/system-generators/$gen"
        grep -q 'exit 0' "$f" || fail "$stage: generator not neutralized $gen"
        [ "$(stat -c '%a' "$f")" = 755 ] || fail "$stage: generator mode $gen"
    done
    [ -f /etc/systemd/system/connman.service.d/60-foreign.conf ] || fail "$stage: foreign drop-in lost"
}

check_restored() {
    stage=$1
    restore_check || fail "$stage: exact original restore failed"
    [ ! -e /rw_data/applaunch-config.json ] || fail "$stage: config not removed"
    for unit in busybox-syslog.service busybox-klogd.service MediaBrowser.service smack-setup.service dbus.service pas-daemon.service dbus-com.lge.car.micom.service Dbuslaunch.service ApplicationLauncher.service dlt.service dlt-system.service carplay_iAP2.service carplay_mdnsd.service connman.service usb-automount.service AudioManager.service iptables-manager.service mof.service auditd.service CryptoService.service mediamanager.service vbtd.service credman.service nua.service sinon.service watchdogd.service; do
        f="/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf"
        [ ! -e "$f" ] || fail "$stage: ui gate drop-in left $unit"
        f="/etc/systemd/system/$unit.d/zz-scourge-systemd-tune.conf"
        [ ! -e "$f" ] || fail "$stage: systemd tune drop-in left $unit"
    done
    [ -f /etc/systemd/system/connman.service.d/60-foreign.conf ] || fail "$stage: foreign drop-in lost"
}

wait_core() {
    n=0
    while [ "$n" -lt 200 ]; do
        body=$(http GET /status 2>/dev/null || true)
        if json_ok "$body"; then return 0; fi
        sleep 0.1
        n=$((n + 1))
    done
    return 1
}

wait_default_applied() {
    n=0
    while [ "$n" -lt 150 ]; do
        if grep -q 'SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER' /app/bin/AppLauncher.sh 2>/dev/null &&
           [ -f /etc/systemd/system/smack-setup.service.d/zz-scourge-smack-cache.conf ] 2>/dev/null &&
           grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml 2>/dev/null &&
           [ ! -s /app/plugins/CCSSportsWidget/CCSSportsWidget.pluginspec ]; then
            return 0
        fi
        sleep 0.1
        n=$((n + 1))
    done
    return 1
}

toggle_control() {
    id=$1
    newword=$2
    body=$(http GET "/control/$id")
    json_ok "$body" || fail "GET $id failed: $body"
    rev=$(json_rev "$body")
    [ -n "$rev" ] || fail "GET $id no revision: $body"
    cur=$(json_value "$body")
    [ "$cur" != "$newword" ] || fail "GET $id already $newword"
    resp=$(http POST "/control/$id?value=$newword&state_revision=$rev")
    json_ok "$resp" || fail "POST $id=$newword failed: $resp"
    [ "$(json_value "$resp")" = "$newword" ] || fail "POST $id value mismatch: $resp"
    [ "$(json_rev "$resp")" != "$rev" ] || fail "POST $id revision did not advance"
    body2=$(http GET "/control/$id")
    [ "$(json_value "$body2")" = "$newword" ] || fail "GET $id after POST mismatch: $body2"
}

echo "DEBLOAT_VM_RUNNER_START"
wait_core || fail "tweaks-core did not answer /status"
wait_default_applied || fail "default-active helpers did not apply within timeout"
# systemd-tune is marked BREAKS UI LOAD and defaults off; exercise its
# explicit toggle path in this disposable lab before checking applied state.
[ "$(json_value "$(http GET /control/debloat.systemd-tune.enabled)")" = false ]     || fail "systemd-tune must start default-off"
toggle_control debloat.systemd-tune.enabled true     || fail "explicit systemd-tune enable failed"
pass apply

check_applied initial
# systemd 225 merged-property checks after the helper daemon-reloads.
prop() {
    systemctl --no-pager show -p "$2" "$1" 2>/dev/null | sed -n "s/^$2=//p" | head -1
}
hasword() {
    for word in $(prop "$1" "$2"); do [ "$word" = "$3" ] && return 0; done
    return 1
}
[ "$(prop smack.mount DefaultDependencies)" = yes ] || fail "smack.mount defaults changed"
[ "$(prop dbus.service Nice)" = -10 ] || fail "dbus.service merged Nice"
[ "$(prop AudioManager.service Nice)" = 0 ] || fail "AudioManager unexpected Nice"
[ "$(prop connman.service Nice)" = 0 ] || fail "connman unexpected Nice"
[ "$(prop carplay_iAP2.service Nice)" = 0 ] || fail "carplay unexpected Nice"
[ "$(prop ApplicationLauncher.service Nice)" = -10 ] || fail "launcher priority missing"
[ "$(prop dlt.service Nice)" = 15 ] || fail "dlt priority missing"
[ "$(prop dlt-system.service Nice)" = 15 ] || fail "dlt-system priority missing"
systemctl --no-pager show -p ExecStart smack-setup.service 2>/dev/null | grep -q 'smack-cache.sh' || fail "smack-setup ExecStart not wrapper"
hasword busybox-syslog.service After fastboot-ui-ready.service || fail "gated unit After gate"
hasword busybox-syslog.service Wants fastboot-ui-ready.service || fail "gated unit Wants gate"
hasword MediaBrowser.service After fastboot-ui-ready.service || fail "MediaBrowser gated"
! hasword connman.service After fastboot-ui-ready.service || fail "connman gated"
! hasword auditd.service After fastboot-ui-ready.service || fail "auditd gated"
! hasword carplay_iAP2.service After fastboot-ui-ready.service || fail "carplay iAP2 gated"
! hasword usb-automount.service After fastboot-ui-ready.service || fail "usb-automount gated"
! hasword mediamanager.service After fastboot-ui-ready.service || fail "mediamanager gated"
! hasword AudioManager.service After fastboot-ui-ready.service || fail "AudioManager gated"
! grep -Rqs 'fastboot-ui-ready' /etc/systemd/system/sinon.service.d /etc/systemd/system/watchdogd.service.d 2>/dev/null || fail "sinon/watchdog gated"
pass merge

# Excluded/critical paths are never (transitively) gated; critical units get
# priority-only tuning with no Unit dependency changes.
assert_has_word() {
    unit=$1; key=$2; word=$3
    for got in $(prop "$unit" "$key"); do [ "$got" = "$word" ] && return 0; done
    fail "unit=$unit prop=$key missing $word in '$(prop "$unit" "$key")'"
}
assert_word_absent() {
    unit=$1; key=$2; word=$3
    for got in $(prop "$unit" "$key"); do
        [ "$got" = "$word" ] && fail "unit=$unit prop=$key unexpectedly has $word"
    done
    return 0
}
assert_not_gated_transitively() {
    start=$1; queue="$start"; seen=" "; count=0
    while [ -n "$queue" ]; do
        set -- $queue; cur=$1; shift; queue=$*
        case "$seen" in *" $cur "*) continue ;; esac
        seen="$seen$cur "; count=$((count + 1))
        [ "$count" -le 120 ] || fail "transitive audit too wide from $start"
        [ "$cur" = "fastboot-ui-ready.service" ] && fail "excluded path reaches gate: $start -> $cur"
        for g in $GATED; do [ "$cur" = "$g" ] && fail "excluded path reaches gated $g: $start"; done
        show=$(systemctl --no-pager show -p After -p Requires -p Requisite \
            -p Wants -p BindsTo "$cur" 2>/dev/null || true)
        case "$show" in *fastboot-ui-ready.service*) fail "excluded path has gate dependency at $cur: $show" ;; esac
        deps=$(printf '%s\n' "$show" | sed -n 's/^[A-Za-z]*=//p')
        for dep in $deps; do
            case "$dep" in ''|-|*@*) continue ;; esac
            case " $seen " in *" $dep "*) ;; *) queue="$queue $dep" ;; esac
        done
    done
}
GATED='busybox-syslog.service busybox-klogd.service MediaBrowser.service'
UNCHANGED='sinon.service watchdogd.service usb-automount.service connman.service iptables-manager.service carplay_iAP2.service carplay_mdnsd.service CryptoService.service auditd.service dlt-system.service mof.service remote.service mediamanager.service credman.service vbtd.service nua.service AudioManager.service'
for unit in $UNCHANGED; do
    assert_word_absent "$unit" After fastboot-ui-ready.service
    assert_word_absent "$unit" Wants fastboot-ui-ready.service
    assert_not_gated_transitively "$unit"
    [ ! -e "/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf" ] || fail "excluded unit has gate drop-in: $unit"
done
for unit in carplay_iAP2.service CryptoService.service connman.service iptables-manager.service mof.service usb-automount.service carplay_mdnsd.service auditd.service; do
    [ "$(prop "$unit" Nice)" = 0 ] || fail "critical unit unexpectedly priority-tuned: $unit"
    assert_word_absent "$unit" After fastboot-ui-ready.service
done
[ "$(prop dlt-system.service Nice)" = 15 ] || fail "dlt-system priority tune missing"
assert_has_word connman.service Before remote-fs-pre.target
assert_has_word iptables-manager.service Before network-pre.target
assert_has_word watchdogd.service After usb-automount.service
pass exclusions

# Isolated SMACK cache hit/permissive/miss behavior under vendor userland.
SIM=/tmp/debloat-smack-sim
rm -rf "$SIM"
mkdir -p "$SIM/tools" "$SIM/log_data/dltlog" "$SIM/log_data/AppUpgrade" \
    "$SIM/rw_data/navi_data" "$SIM/rw_data/app_data/AppMediaPlayer" \
    "$SIM/dev" "$SIM/tmp" "$SIM/media/usb" "$SIM/sys/fs/smackfs" \
    "$SIM/sys/module/micom/parameters" "$SIM/etc"
: > "$SIM/etc/update_start_5w.sh.ori"
printf 'Privileged\n' > "$SIM/etc/update_start_5w.sh.ori.SMACK64EXEC"
for spec in "log_data/dltlog:Log::dlt_vcrm" "log_data/AppUpgrade:Log::upgrade" \
    "rw_data/navi_data:Data::navi" \
    "rw_data/app_data/AppMediaPlayer:Data::mediaplayer"; do
    printf '%s\n' "${spec#*:}" > "$SIM/${spec%%:*}.SMACK64"
done
for dev in i2c-1 ttyIAP20 i2c-0 i2c-5 i2c-6 ttyS1 ttyS0 ttyGPS spidevDMB mfd-iap2; do : > "$SIM/dev/$dev"; done
printf 'nameserver 127.0.0.1\n' > "$SIM/tmp/resolv.conf"
printf '1\n' > "$SIM/sys/module/micom/parameters/optUNECE"
printf '0\n' > "$SIM/sys/fs/smackfs/bringup-switch"
printf 'initial\n' > "$SIM/sys/fs/smackfs/onlycap"
cat > "$SIM/tools/attr" <<'ATTR'
#!/bin/sh
[ "$1" = "-Sq" ] && [ "$2" = "-g" ] && [ "$#" -eq 4 ] || exit 2
sidecar="$4.$3"
[ -f "$sidecar" ] || exit 1
cat "$sidecar"
ATTR
cat > "$SIM/tools/chsmack" <<'CHS'
#!/bin/sh
printf '%s\n' "$*" >> "$TEST_CHSMACK_LOG"
exit 0
CHS
cat > "$SIM/tools/vendor" <<'VEND'
#!/bin/sh
printf 'vendor-ran\n' >> "$TEST_VENDOR_LOG"
exit 0
VEND
chmod 755 "$SIM/tools/attr" "$SIM/tools/chsmack" "$SIM/tools/vendor"
export TEST_CHSMACK_LOG="$SIM/chsmack.log" TEST_VENDOR_LOG="$SIM/vendor.log"
SMACK_CACHE_ROOT="$SIM" SMACK_CACHE_VENDOR_SCRIPT="$SIM/tools/vendor" \
    SMACK_CACHE_ATTR="$SIM/tools/attr" SMACK_CACHE_CHSMACK="$SIM/tools/chsmack" \
    SMACK_CACHE_LOG="$SIM/log_data/debloat-smack-cache.log" \
    /bin/sh /app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh \
    || fail "smack cache-hit simulation"
[ ! -e "$SIM/vendor.log" ] || fail "smack hit unexpectedly ran vendor"
grep -Fq 'App::usbautomount' "$SIM/chsmack.log" || fail "smack hit missing usb label"
grep -Fq 'App::upgrade' "$SIM/chsmack.log" || fail "smack hit missing update label"
grep -Fq 'Privileged' "$SIM/sys/fs/smackfs/onlycap" || fail "smack hit missing onlycap append"
[ "$(cat "$SIM/sys/fs/smackfs/bringup-switch")" = 0 ] || fail "smack hit changed bringup for optUNECE=1"
printf 'Stage-4 SMACK flag.\n' > "$SIM/etc/smack_permissive"
printf '0\n' > "$SIM/sys/fs/smackfs/bringup-switch"
printf 'initial\n' > "$SIM/sys/fs/smackfs/onlycap"
SMACK_CACHE_ROOT="$SIM" SMACK_CACHE_VENDOR_SCRIPT="$SIM/tools/vendor" \
    SMACK_CACHE_ATTR="$SIM/tools/attr" SMACK_CACHE_CHSMACK="$SIM/tools/chsmack" \
    SMACK_CACHE_LOG="$SIM/log_data/debloat-smack-cache.log" \
    /bin/sh /app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh \
    || fail "smack permissive simulation"
[ ! -e "$SIM/vendor.log" ] || fail "smack permissive hit ran vendor"
[ "$(cat "$SIM/sys/fs/smackfs/bringup-switch")" = 1 ] || fail "smack permissive bringup"
[ "$(cat "$SIM/sys/fs/smackfs/onlycap")" = "-" ] || fail "smack permissive onlycap"
rm -f "$SIM/etc/smack_permissive" "$SIM/log_data/dltlog.SMACK64"
SMACK_CACHE_ROOT="$SIM" SMACK_CACHE_VENDOR_SCRIPT="$SIM/tools/vendor" \
    SMACK_CACHE_ATTR="$SIM/tools/attr" SMACK_CACHE_CHSMACK="$SIM/tools/chsmack" \
    SMACK_CACHE_LOG="$SIM/log_data/debloat-smack-cache.log" \
    /bin/sh /app/share/scourge/packages/tweaks-debloat-smack-cache/bin/smack-cache.sh \
    || fail "smack cache-miss simulation"
grep -Fq 'vendor-ran' "$SIM/vendor.log" || fail "smack miss did not run vendor"
pass smack-wrapper

# Gate service when the toggle is off must release immediately even when a
# splash PIDOF would otherwise keep it waiting.
state=/rw_data/tweaks/debloat/ui-gate/state
before=$(date +%s)
echo off > "$state"
UI_GATE_PIDOF=/bin/false UI_GATE_STATE="$state" UI_GATE_LOG=/log_data/debloat-ui-gate.log \
    /bin/sh /app/share/scourge/packages/tweaks-debloat-ui-gate/bin/ui-ready-gate.sh
after=$(date +%s)
[ $((after - before)) -le 2 ] || fail "gate off path did not release promptly"
grep -q 'debloat toggle off; releasing gate immediately' /log_data/debloat-ui-gate.log || fail "gate off log missing"
echo on > "$state"
pass gate-off

# Gate waits for a live early-background PID and releases on its exit (not
# failsafe), exercised directly under vendor userland.
cat > /opt/debloat-vm/fake-pidof <<'PIDEOF2'
#!/bin/sh
if [ "$1" = "early-background" ]; then printf '%s\n' "$FAKE_EARLY_PID"; fi
PIDEOF2
chmod 755 /opt/debloat-vm/fake-pidof
/bin/sleep 1 &
gate_pid=$!
gate_start=$(date +%s)
FAKE_EARLY_PID=$gate_pid UI_GATE_PIDOF=/opt/debloat-vm/fake-pidof \
    UI_GATE_STATE="$state" UI_GATE_LOG=/log_data/debloat-ui-gate.log \
    UI_GATE_APPEAR_TICKS=50 UI_GATE_EXIT_TICKS=150 UI_GATE_POLL=0.03 \
    /bin/sh /app/share/scourge/packages/tweaks-debloat-ui-gate/bin/ui-ready-gate.sh
wait "$gate_pid" 2>/dev/null || true
gate_end=$(date +%s)
grep -Fq "early-background pid=$gate_pid" /log_data/debloat-ui-gate.log \
    || fail "gate did not observe fake early-background"
pass gate-wait
[ $((gate_end - gate_start)) -ge 1 ] || fail "gate did not wait for early-background exit"
grep -Fq 'early-background exited after' /log_data/debloat-ui-gate.log \
    || fail "gate did not release on splash exit"
if tail -n 8 /log_data/debloat-ui-gate.log | grep -Fq 'failsafe'; then
    fail "gate used failsafe instead of splash exit"
fi
pass gate-release

# Toggle all seven controls off through the loopback API; verify exact
# original restore, then toggle on and verify apply again.
for id in debloat.preload.enabled debloat.dlt-throttle.enabled debloat.home-qml.enabled debloat.plugin-trim.enabled debloat.smack-cache.enabled debloat.ui-gate.enabled debloat.systemd-tune.enabled; do
    toggle_control "$id" false || fail "toggle off $id"
done
check_restored toggle-off
# systemd merged properties are back to vendor values after toggle-off.
[ "$(prop smack.mount DefaultDependencies)" = yes ] || fail "toggle-off smack.mount defaults"
[ "$(prop ApplicationLauncher.service Nice)" = 0 ] || fail "toggle-off ApplicationLauncher Nice"
[ "$(prop dlt.service Nice)" = 0 ] || fail "toggle-off dlt Nice"
[ "$(prop dbus.service Nice)" = 0 ] || fail "toggle-off dbus.service Nice"
[ "$(prop connman.service Nice)" = 0 ] || fail "toggle-off connman Nice"
! hasword busybox-syslog.service After fastboot-ui-ready.service || fail "toggle-off gated unit After"
systemctl --no-pager show -p ExecStart smack-setup.service 2>/dev/null | grep -q '/etc/smack_setup.sh' || fail "toggle-off smack-setup ExecStart"
if systemctl --no-pager show -p ExecStart smack-setup.service 2>/dev/null | grep -q 'smack-cache.sh'; then
    fail "toggle-off smack-setup still wrapper"
fi
pass restore
pass toggle-off

for id in debloat.preload.enabled debloat.dlt-throttle.enabled debloat.home-qml.enabled debloat.plugin-trim.enabled debloat.smack-cache.enabled debloat.ui-gate.enabled debloat.systemd-tune.enabled; do
    toggle_control "$id" true || fail "toggle on $id"
done
check_applied toggle-on
# systemd must have picked up the re-added drop-ins as well.
hasword busybox-syslog.service After fastboot-ui-ready.service || fail "toggle-on systemd reload"
pass toggle-on

# Invalid value is rejected with no state change.
bad_rev=$(json_rev "$(http GET /control/debloat.preload.enabled)")
body=$(http POST "/control/debloat.preload.enabled?value=banana&state_revision=$bad_rev" || true)
status=$(cat /tmp/debloat-http-status 2>/dev/null || true)
[ "$status" = 400 ] || fail "invalid value status=$status body=$body"
[ "$(json_value "$(http GET /control/debloat.preload.enabled)")" = true ] || fail "invalid value changed state"
pass validation

# Simulated uninstall while active: core detects the missing package helper
# and restores via the runtime copy, then removes state.
rm -rf /app/share/scourge/packages/tweaks-debloat-home-qml
n=0
while [ "$n" -lt 80 ]; do
    if ! grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml 2>/dev/null &&
       ! grep -q 'SCOURGE_DEBLOAT_HOME_QML_MARKER' /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Screen_HomeScreen_Widget_Advanced.qml 2>/dev/null &&
       [ ! -e /rw_data/tweaks/debloat/home-qml ]; then
        break
    fi
    sleep 0.1
    n=$((n + 1))
done
[ "$n" -lt 80 ] || fail "uninstall cleanup did not restore home-qml"
# Uninstall systemd-tune while active: generators and drop-ins restore exactly.
rm -rf /app/share/scourge/packages/tweaks-debloat-systemd-tune
n=0
while [ "$n" -lt 80 ]; do
    restored=1
    for gen in systemd-dbus1-generator systemd-debug-generator systemd-gpt-auto-generator systemd-hibernate-resume-generator systemd-rc-local-generator systemd-system-update-generator; do
        cmp -s "$ORIG/lib/systemd/system-generators/$gen" "/lib/systemd/system-generators/$gen" || restored=0
    done
    [ ! -e /etc/systemd/system/connman.service.d/zz-scourge-systemd-tune.conf ] || restored=0
    [ ! -e /rw_data/tweaks/debloat/systemd-tune ] || restored=0
    [ "$restored" = 1 ] && break
    sleep 0.1
    n=$((n + 1))
done
[ "$n" -lt 80 ] || fail "uninstall cleanup did not restore systemd-tune"
for gen in systemd-dbus1-generator systemd-debug-generator systemd-gpt-auto-generator systemd-hibernate-resume-generator systemd-rc-local-generator systemd-system-update-generator; do
    [ "$(stat -c '%a' "/lib/systemd/system-generators/$gen")" = 755 ] || fail "uninstall generator mode $gen"
done
[ -f /etc/systemd/system/connman.service.d/60-foreign.conf ] || fail "uninstall lost foreign drop-in"
pass uninstall-cleanup

# Logs live under /log_data, state under /rw_data/tweaks/debloat.
[ -f /log_data/debloat-preload.log ] || fail "missing preload log"
if find /rw_data -name 'debloat-*.log' 2>/dev/null | grep -q .; then
    fail "debloat log found under /rw_data"
fi
pass logs
pass done
echo "DEBLOAT_VM_DONE"
exit 0
