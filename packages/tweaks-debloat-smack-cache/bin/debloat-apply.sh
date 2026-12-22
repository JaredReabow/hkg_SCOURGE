#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the smack-setup.service drop-in that routes the boot wrapper
# to the first-party SMACK cache. Original /etc/smack_setup.sh is never
# edited. Toggle-off removes only our drop-in and reloads systemd; the cache
# wrapper also checks the toggle state file and delegates to the vendor script
# unchanged when off.
set -u
PLUGIN=smack-cache
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-smack-cache: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

PKG_DIR=$(CDPATH= cd -- "$(dirname -- "$SELF")/.." 2>/dev/null && pwd) || PKG_DIR=.
DROPIN_SRC="${SCOURGE_SMACK_CACHE_DROPIN:-$PKG_DIR/systemd/smack-setup-dropin.conf}"
DROPIN=$(dbl_rpath /etc/systemd/system/smack-setup.service.d/zz-scourge-smack-cache.conf)
KEY=dropin-smack-cache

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
    [ -f "$DROPIN_SRC" ] || { dbl_log "ERROR: missing drop-in source $DROPIN_SRC"; return 1; }
    dbl_copy_runtime_helper "$SELF" || {
        dbl_log "ERROR: cannot store runtime restore copy"
        return 1
    }
    if ! dbl_apply_new_dropin "$KEY" "$DROPIN" "$DROPIN_SRC"; then
        dbl_log "ERROR: failed to install SMACK cache drop-in"
        return 1
    fi
    dbl_daemon_reload
    dbl_mark_applied "$PKG_DIR" || return 1
    return 0
}

do_disable() {
    rc=0
    if [ -d "$DBL_SNAP" ]; then
        dbl_restore_one "$KEY" "$DROPIN" || rc=1
        if [ "$rc" = 0 ]; then
            # Preserve the directory list for retry if a file restore failed.
            dbl_restore_dirs || rc=1
        fi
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
