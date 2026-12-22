#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the Tier-1 persistent DLT boot throttle in
# /rw_data/dlt/dlt.conf: ContextLogLevel=2, ForceContextLogLevelAndTraceStatus=1,
# LoggingMode=0. Other key=value lines are preserved. The exact prior file
# bytes, mode, owner and xattrs are snapshotted first and restored on
# toggle-off/uninstall.
set -u
PLUGIN=dlt-throttle
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-dlt-throttle: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

HERE=${SELF%/*}
[ -n "$HERE" ] || HERE=.
PKG_DIR=$(CDPATH= cd -- "$HERE/.." 2>/dev/null && pwd) || PKG_DIR=$HERE

TARGET=$(dbl_rpath /rw_data/dlt/dlt.conf)
KEY=dlt-conf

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
    if [ ! -e "$TARGET" ]; then
        dbl_log "no dlt.conf present; nothing to throttle"
        dbl_copy_runtime_helper "$SELF" || return 1
        dbl_mark_applied "$PKG_DIR" || return 1
        return 0
    fi
    dbl_copy_runtime_helper "$SELF" || {
        dbl_log "ERROR: cannot store runtime restore copy"
        return 1
    }
    [ -f "$TARGET" ] && [ ! -L "$TARGET" ] || {
        dbl_log "ERROR: dlt.conf is not a regular file"
        return 1
    }
    for key in ContextLogLevel ForceContextLogLevelAndTraceStatus LoggingMode; do
        grep -q "^[[:space:]]*$key[[:space:]]*=" "$TARGET" 2>/dev/null || {
            dbl_log "ERROR: dlt.conf missing expected key $key; refusing"
            return 1
        }
    done
    dbl_work_file dlt.conf >/dev/null || return 1
    tmp="$DBL_STATE/work/dlt.conf"
    sed \
        -e 's/^[[:space:]]*ContextLogLevel[[:space:]]*=.*/ContextLogLevel = 2/' \
        -e 's/^[[:space:]]*ForceContextLogLevelAndTraceStatus[[:space:]]*=.*/ForceContextLogLevelAndTraceStatus = 1/' \
        -e 's/^[[:space:]]*LoggingMode[[:space:]]*=.*/LoggingMode = 0/' \
        "$TARGET" > "$tmp" 2>/dev/null || {
        dbl_log "ERROR: dlt.conf transform failed"
        return 1
    }
    if ! grep -q '^ContextLogLevel = 2$' "$tmp" ||
       ! grep -q '^ForceContextLogLevelAndTraceStatus = 1$' "$tmp" ||
       ! grep -q '^LoggingMode = 0$' "$tmp"; then
        dbl_log "ERROR: dlt.conf transform verification failed"
        return 1
    fi
    if ! dbl_apply_file "$KEY" "$TARGET" "$tmp" 644 0 0; then
        dbl_log "ERROR: failed to write throttled dlt.conf"
        return 1
    fi
    rm -f "$tmp" 2>/dev/null || true
    dbl_mark_applied "$PKG_DIR" || return 1
    return 0
}

do_disable() {
    rc=0
    [ -d "$DBL_SNAP" ] || {
        dbl_clear_applied
        dbl_log "nothing to restore"
        return 0
    }
    dbl_restore_one "$KEY" "$TARGET" || rc=1
    dbl_restore_dirs || rc=1
    if [ "$rc" = 0 ]; then
        dbl_clear_applied
        rm -rf "$DBL_SNAP" 2>/dev/null || true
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
