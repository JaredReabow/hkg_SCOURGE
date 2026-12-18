#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# First-party SMACK setup cache wrapper for tweaks-debloat-smack-cache (WIP, VM-tested;
# not car-validated). Installed as a drop-in ExecStart override for
# smack-setup.service; /etc/smack_setup.sh itself is never edited.
#
# Cache hit requires the marker SMACK64EXEC=Privileged and the four sentinel
# labels below. On a miss the vendor /etc/smack_setup.sh runs unchanged and
# its exit status is propagated. On a hit only the transient /dev, /media/usb,
# /tmp/resolv.conf and /update/usb labels are refreshed, then the vendor
# optUNECE, /etc/smack_permissive, bringup-switch and onlycap semantics are
# applied. No stamp or state file is written, so package removal has no extra
# state to clean. Logs stay under /log_data.
set -u

ROOT=${SMACK_CACHE_ROOT:-}
if [ -n "$ROOT" ]; then
    ROOT=${ROOT%/}
fi
VENDOR=${SMACK_CACHE_VENDOR_SCRIPT:-/etc/smack_setup.sh}
CHSMACK=${SMACK_CACHE_CHSMACK:-/sbin/chsmack}
ATTR=${SMACK_CACHE_ATTR:-/usr/bin/attr}
LOG=${SMACK_CACHE_LOG:-$ROOT/log_data/debloat-smack-cache.log}
LOGDIR=${LOG%/*}
KMSG=${SMACK_CACHE_KMSG:-$ROOT/dev/kmsg}
SMACKFS="$ROOT/sys/fs/smackfs"
SMACKFS_ALT="$ROOT/smack"

log() {
    ts=$(date -u '+%Y-%m-%dT%H:%M:%SZ' 2>/dev/null) || ts=unknown
    if [ "$LOGDIR" = "$LOG" ] || [ ! -d "$LOGDIR" ]; then
        return 0
    fi
    if [ -f "$LOG" ]; then
        sz=$(wc -c < "$LOG" 2>/dev/null | tr -d ' \n')
        case "$sz" in
            ''|*[!0-9]*) ;;
            *)
                if [ "$sz" -gt 32768 ]; then
                    tmp="$LOG.tmp.$$"
                    if tail -c 16384 "$LOG" > "$tmp" 2>/dev/null; then
                        mv -f "$tmp" "$LOG" 2>/dev/null ||
                            rm -f "$tmp" 2>/dev/null || true
                    else
                        rm -f "$tmp" 2>/dev/null || true
                    fi
                fi
                ;;
        esac
    fi
    printf '%s %s\n' "$ts" "$*" >> "$LOG" 2>/dev/null || true
}

kmsg() {
    if [ -e "$KMSG" ] || [ -d "${KMSG%/*}" ]; then
        printf '%s\n' "$*" > "$KMSG" 2>/dev/null || true
    fi
}

attr_get() {
    [ -x "$ATTR" ] || return 1
    "$ATTR" -Sq -g "$1" "$2" 2>/dev/null | tr -d '\r\n'
}

run_vendor() {
    reason=$1
    log "cache miss ($reason): running vendor $VENDOR"
    if [ -x "$VENDOR" ]; then
        "$VENDOR"
        rc=$?
    else
        /bin/sh "$VENDOR"
        rc=$?
    fi
    log "vendor setup finished rc=$rc"
    exit "$rc"
}

# The Tweaks debloat toggle delegates to the vendor script unchanged when the
# plugin state is off. State lives under /rw_data/tweaks/debloat; absence of
# the state file means the default-active cache is enabled.
STATE_FILE="$ROOT/rw_data/tweaks/debloat/smack-cache/state"
if [ -f "$STATE_FILE" ] && grep -qx 'off' "$STATE_FILE" 2>/dev/null; then
    log "cache disabled by Tweaks toggle: running vendor $VENDOR unchanged"
    if [ -x "$VENDOR" ]; then
        "$VENDOR"
        exit $?
    fi
    /bin/sh "$VENDOR"
    exit $?
fi

# The nosmack flag selects the vendor's cleanup/permissive branch (exit 5).
# Always delegate it unchanged; never cache across that branch.
if [ -e "$ROOT/etc/smackhi" ]; then
    run_vendor "smackhi present"
fi

if [ ! -r "$VENDOR" ]; then
    run_vendor "vendor script unreadable"
fi
if [ ! -x "$ATTR" ] || [ ! -x "$CHSMACK" ]; then
    run_vendor "attr or chsmack unavailable"
fi

marker="$ROOT/etc/update_start_5w.sh.ori"
if [ ! -e "$marker" ] ||
   [ "$(attr_get SMACK64EXEC "$marker" || true)" != "Privileged" ]; then
    run_vendor "marker not Privileged"
fi

cache_ok=1
check_sentinel() {
    rel=$1
    want=$2
    path="$ROOT$rel"
    if [ ! -e "$path" ]; then
        cache_ok=0
        log "sentinel missing $rel"
        return 0
    fi
    got=$(attr_get SMACK64 "$path" || true)
    if [ "$got" != "$want" ]; then
        cache_ok=0
        log "sentinel mismatch $rel want=$want got=${got:-none}"
    fi
}

check_sentinel /log_data/dltlog "Log::dlt_vcrm"
check_sentinel /log_data/AppUpgrade "Log::upgrade"
check_sentinel /rw_data/navi_data "Data::navi"
check_sentinel /rw_data/app_data/AppMediaPlayer "Data::mediaplayer"
if [ "$cache_ok" != 1 ]; then
    run_vendor "sentinel labels not ready"
fi

log "cache hit: refreshing transient labels and bring-up state"

label_dir() {
    rel=$1
    label=$2
    path="$ROOT$rel"
    [ -e "$path" ] || return 0
    "$CHSMACK" -L -ra "$label" "$path" >/dev/null 2>&1 ||
        log "chsmack label failed for $rel"
    "$CHSMACK" -L -rt "$path" >/dev/null 2>&1 ||
        log "chsmack transmute failed for $rel"
}

label_dir /dev/i2c-1 "System::i2c-1"
label_dir /dev/ttyIAP20 "System::iap20"
label_dir /dev/i2c-0 "System::rvmsvmcamera"
label_dir /dev/i2c-5 "System::rvmsvmcamera"
label_dir /dev/i2c-6 "System::indoorcamera"
label_dir /dev/ttyS1 "System::micominterface"
label_dir /dev/ttyS0 "System::bluetooth"
label_dir /dev/ttyGPS "System::GPS"
label_dir /dev/spidevDMB "System::euradio"
label_dir /dev/mfd-iap2 "System::iap20"

if [ -e "$ROOT/media/usb" ]; then
    "$CHSMACK" -t -a "App::usbautomount" "$ROOT/media/usb" \
        >/dev/null 2>&1 || log "chsmack usb label failed"
fi

if [ -e "$ROOT/tmp/resolv.conf" ]; then
    "$CHSMACK" -L -a "App::connman" "$ROOT/tmp/resolv.conf" \
        >/dev/null 2>&1 || log "chsmack resolv label failed"
fi

# Match the vendor /update/usb/bin scratch labels refreshed on every run.
if mkdir -p "$ROOT/update/usb/bin" 2>/dev/null; then
    for ub in AppUpgrade AppScomoUpgrade; do
        target="$ROOT/update/usb/bin/$ub"
        [ -e "$target" ] || touch "$target" 2>/dev/null || true
        if [ -e "$target" ]; then
            "$CHSMACK" -e "App::upgrade" "$target" >/dev/null 2>&1 ||
                log "chsmack update label failed for $ub"
        fi
    done
fi

# Mirror the deployed vendor/patched smack_setup.sh finalization exactly:
# - bringup-switch=1 for optUNECE=0 or when /etc/smack_permissive exists;
# - with /etc/smack_permissive, write "-" to onlycap instead of appending
#   Privileged; otherwise append Privileged for a Privileged marker.
permissive=0
if [ -e "$ROOT/etc/smack_permissive" ]; then
    permissive=1
fi
unece=$(cat "$ROOT/sys/module/micom/parameters/optUNECE" 2>/dev/null || true)
if [ "$unece" = "0" ] || [ "$permissive" = 1 ]; then
    bringup_target=""
    if [ -e "$SMACKFS/bringup-switch" ]; then
        bringup_target="$SMACKFS/bringup-switch"
    elif [ -e "$SMACKFS_ALT/bringup-switch" ]; then
        bringup_target="$SMACKFS_ALT/bringup-switch"
    fi
    if [ -n "$bringup_target" ]; then
        echo 1 > "$bringup_target" 2>/dev/null ||
            log "could not write bringup-switch"
    fi
fi

marker_label=$(attr_get SMACK64EXEC "$marker" || true)
if [ "$marker_label" = "Privileged" ]; then
    onlycap_target=""
    if [ -e "$SMACKFS/onlycap" ]; then
        onlycap_target="$SMACKFS/onlycap"
    elif [ -e "$SMACKFS_ALT/onlycap" ]; then
        onlycap_target="$SMACKFS_ALT/onlycap"
    fi
    if [ -n "$onlycap_target" ]; then
        if [ "$permissive" = 1 ]; then
            printf '%s' '-' > "$onlycap_target" 2>/dev/null ||
                log "could not clear onlycap"
        else
            echo Privileged >> "$onlycap_target" 2>/dev/null ||
                log "could not append onlycap"
        fi
    fi
else
    kmsg "[SMACK] Relabel is required."
    sync 2>/dev/null || true
fi

log "fast path complete"
exit 0
