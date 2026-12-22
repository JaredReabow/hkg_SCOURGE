#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the three safe UI-gate drop-ins. The gate unit itself is a
# normal package file enabled by the manager; its script exits immediately
# when the plugin toggle state is off. Toggle-off removes our drop-ins and
# reloads systemd. UI/audio/CarPlay/network/watchdog units are never gated.
set -u
PLUGIN=ui-gate
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-ui-gate: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

PKG_DIR=$(CDPATH= cd -- "$(dirname -- "$SELF")/.." 2>/dev/null && pwd) || PKG_DIR=.
UNITS='busybox-syslog.service busybox-klogd.service MediaBrowser.service'

restore_all() {
    rc=0
    for unit in $UNITS; do
        dest=$(dbl_rpath "/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf")
        dbl_restore_one "gate-$unit" "$dest" || rc=1
    done
    if [ "$rc" = 0 ]; then
        # Preserve the directory list for retry if a file restore failed.
        dbl_restore_dirs || rc=1
    fi
    return "$rc"
}

do_enable() {
    dbl_begin_rw || exit 1
    if [ -f "$DBL_STATE/applied" ]; then
        if dbl_payload_matches "$PKG_DIR"; then
            dbl_log "already applied"
            return 0
        fi
        # The installed package payload changed since the marker was written
        # (upgrade): restore the exact originals first, then re-apply the new
        # payload so changed bytes never stay certified as current.
        dbl_log "payload changed; restoring originals before re-apply"
        do_disable || {
            dbl_log "ERROR: cannot restore originals before re-apply"
            return 1
        }
    fi
    dbl_copy_runtime_helper "$SELF" || {
        dbl_log "ERROR: cannot store runtime restore copy"
        restore_all >/dev/null 2>&1 || true
        return 1
    }
    for unit in $UNITS; do
        src="$PKG_DIR/systemd/dropins/$unit.conf"
        [ -f "$src" ] || {
            dbl_log "ERROR: missing drop-in source $src"
            restore_all >/dev/null 2>&1 || true
            return 1
        }
        dest=$(dbl_rpath "/etc/systemd/system/$unit.d/zz-scourge-ui-gate.conf")
        if ! dbl_apply_new_dropin "gate-$unit" "$dest" "$src"; then
            dbl_log "ERROR: failed to install UI gate drop-in for $unit"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
    done
    dbl_daemon_reload
    dbl_mark_applied "$PKG_DIR" || return 1
    return 0
}

do_disable() {
    rc=0
    if [ -d "$DBL_SNAP" ]; then
        restore_all || rc=1
    else
        dbl_log "nothing to restore"
    fi
    if [ "$rc" = 0 ]; then
        dbl_clear_applied
        rm -rf "$DBL_SNAP" 2>/dev/null || true
        dbl_daemon_reload
        dbl_log "restore complete"
    else
        dbl_log "ERROR: restore incomplete; keeping snapshot for retry"
    fi
    return "$rc"
}

case "${1:-}" in
    enable) do_enable; rc=$? ;;
    disable|restore) do_disable; rc=$? ;;
    *) echo "usage: $0 enable|disable" >&2; exit 2 ;;
esac
dbl_release_root
exit "$rc"
