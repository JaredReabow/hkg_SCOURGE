#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the tweaks-debloat-preload Tier-1 changes: the IONIQ 5
# reordered AppLauncher schedule merged with the A2 four-preload deferral,
# and the JIT AppLauncher wrapper (no pause gate on main). Exact originals
# (bytes, mode, owner and xattrs) are snapshotted before writing and restored
# on toggle-off or uninstall cleanup.
set -u
PLUGIN=preload
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-preload: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

HERE=${SELF%/*}
[ -n "$HERE" ] || HERE=.
PKG_DIR=$(CDPATH= cd -- "$HERE/.." 2>/dev/null && pwd) || PKG_DIR=$HERE
DESIRED_CONFIG="${SCOURGE_PRELOAD_CONFIG:-$PKG_DIR/config/applaunch-config.json}"
WRAPPER_SRC="${SCOURGE_PRELOAD_WRAPPER:-$PKG_DIR/bin/applauncher-wrapper.sh}"
TARGET_CONFIG=$(dbl_rpath /rw_data/applaunch-config.json)
TARGET_WRAPPER=$(dbl_rpath /app/bin/AppLauncher.sh)

source_present() {
    [ -f "$DESIRED_CONFIG" ] || { dbl_log "ERROR: missing desired config $DESIRED_CONFIG"; return 1; }
    [ -f "$WRAPPER_SRC" ] || { dbl_log "ERROR: missing wrapper source $WRAPPER_SRC"; return 1; }
    return 0
}

wrapper_gate_ok() {
    [ -f "$TARGET_WRAPPER" ] || return 1
    grep -q 'AppLauncher' "$TARGET_WRAPPER" 2>/dev/null || return 1
    grep -q 'QV4_FORCE_INTERPRETER' "$TARGET_WRAPPER" 2>/dev/null || return 1
    grep -q 'LD_LIBRARY_PATH' "$TARGET_WRAPPER" 2>/dev/null || return 1
    ! grep -q 'SCOURGE_DEBLOAT_APPLAUNCHER_WRAPPER' "$TARGET_WRAPPER" 2>/dev/null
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
    source_present || return 1
    dbl_copy_runtime_helper "$SELF" || {
        dbl_log "ERROR: cannot store runtime restore copy"
        return 1
    }
    if [ ! -f "$DBL_SNAP/applauncher-wrapper.kind" ]; then
        if ! wrapper_gate_ok; then
            dbl_log "ERROR: /app/bin/AppLauncher.sh does not match the expected stock wrapper; refusing"
            return 1
        fi
    fi
    if ! dbl_apply_file applaunch-config "$TARGET_CONFIG" "$DESIRED_CONFIG" 644 0 0; then
        dbl_log "ERROR: failed to apply preload schedule"
        return 1
    fi
    if ! dbl_apply_file applauncher-wrapper "$TARGET_WRAPPER" "$WRAPPER_SRC" 755 0 0; then
        dbl_log "ERROR: failed to apply AppLauncher wrapper; rolling back schedule"
        dbl_restore_one applaunch-config "$TARGET_CONFIG" >/dev/null 2>&1 || true
        return 1
    fi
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
    dbl_restore_one applauncher-wrapper "$TARGET_WRAPPER" || rc=1
    dbl_restore_one applaunch-config "$TARGET_CONFIG" || rc=1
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
