#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Tier-1 optional dead EU plugin trim: empties the six inapplicable
# AssistantWindow .pluginspec files while preserving each exact original
# bytes, mode, owner and xattrs in the snapshot for toggle-off/uninstall.
set -u
PLUGIN=plugin-trim
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-plugin-trim: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

HERE=${SELF%/*}
[ -n "$HERE" ] || HERE=.
PKG_DIR=$(CDPATH= cd -- "$HERE/.." 2>/dev/null && pwd) || PKG_DIR=$HERE

PLUGIN_SPECS='
/app/plugins/CCSSportsWidget/CCSSportsWidget.pluginspec
/app/plugins/DriverTalkWidget/DriverTalkWidget.pluginspec
/app/plugins/PHEVVehicleOSDWidget/PHEVVehicleOSDWidget.pluginspec
/app/plugins/WorldCupWidget/WorldCupWidget.pluginspec
/app/plugins/OlympicsWidget/OlympicsWidget.pluginspec
/app/plugins/NModeAwWidget/NModeAwWidget.pluginspec
'

restore_all() {
    rc=0
    index=0
    for rel in $PLUGIN_SPECS; do
        target=$(dbl_rpath "$rel")
        dbl_restore_one "plugin-$index" "$target" || rc=1
        index=$((index + 1))
    done
    dbl_restore_dirs || rc=1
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
        return 1
    }
    dbl_work_file empty >/dev/null || return 1
    empty="$DBL_STATE/work/empty"
    : > "$empty" 2>/dev/null || { dbl_log "ERROR: cannot create empty temp file"; return 1; }
    index=0
    for rel in $PLUGIN_SPECS; do
        target=$(dbl_rpath "$rel")
        key="plugin-$index"
        index=$((index + 1))
        if [ ! -e "$target" ]; then
            dbl_log "plugin spec absent; skipped $rel"
            continue
        fi
        if [ -L "$target" ] || [ ! -f "$target" ]; then
            dbl_log "ERROR: plugin spec is not a regular file: $rel"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
        if [ ! -s "$target" ] && [ ! -f "$DBL_SNAP/$key.kind" ]; then
            dbl_log "ERROR: plugin spec is unexpectedly empty: $rel"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
        if ! dbl_apply_file "$key" "$target" "$empty" 644 0 0; then
            dbl_log "ERROR: failed to trim $rel"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
    done
    rm -f "$empty" 2>/dev/null || true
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
