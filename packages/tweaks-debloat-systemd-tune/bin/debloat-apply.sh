#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the systemd-tune plugin assets:
#   - 7 additive priority-only drop-ins (no ordering/default-dependency edits)
#   - 6 hash-gated no-op generator replacements under /lib
# Every existing original drop-in/generator is snapshotted with bytes, mode,
# owner and xattrs and restored exactly on toggle-off/uninstall.
set -u
PLUGIN=systemd-tune
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-systemd-tune: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

PKG_DIR=$(CDPATH= cd -- "$(dirname -- "$SELF")/.." 2>/dev/null && pwd) || PKG_DIR=.
UNITS='ApplicationLauncher.service Dbuslaunch.service dbus-com.lge.car.micom.service dbus.service pas-daemon.service dlt.service dlt-system.service'
GENERATORS='systemd-dbus1-generator systemd-debug-generator systemd-gpt-auto-generator systemd-hibernate-resume-generator systemd-rc-local-generator systemd-system-update-generator'

# Pins match config/firmware_locks.env SYSTEMD_GEN_* entries.
expected_generator_sha() {
    case "$1" in
        systemd-dbus1-generator) echo 94d83209ea641bde47173d86912c9f8b2655b9c4c8bac76ce8f1d6830940369f ;;
        systemd-debug-generator) echo 16eeba98041ca7a03beec3b8bd4abb27ea6d93a90c171e8bdcee963060514e59 ;;
        systemd-gpt-auto-generator) echo 2fbbba461b8c33df23a1c6ad378a02487a5dc689ca51229378de47e2260204bb ;;
        systemd-hibernate-resume-generator) echo 1aa3edcd01881c162903644121aefd6a4c2709260223698e7ce52cef6daf3b68 ;;
        systemd-rc-local-generator) echo 282fc91320aec87b86e2ff7b392b7739dffb1a4f69eb9a5f96e53cb7531ab297 ;;
        systemd-system-update-generator) echo d464f3e39d9bedf952bb68e0c3ae7be6bfd8c26a5a5a52cbbc00371f06e8b3e3 ;;
        *) return 1 ;;
    esac
}

restore_all() {
    rc=0
    for gen in $GENERATORS; do
        target=$(dbl_rpath "/lib/systemd/system-generators/$gen")
        dbl_restore_one "gen-$gen" "$target" || rc=1
    done
    for unit in $UNITS; do
        target=$(dbl_rpath "/etc/systemd/system/$unit.d/zz-scourge-systemd-tune.conf")
        dbl_restore_one "dropin-$unit" "$target" || rc=1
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
        dest=$(dbl_rpath "/etc/systemd/system/$unit.d/zz-scourge-systemd-tune.conf")
        if ! dbl_apply_new_dropin "dropin-$unit" "$dest" "$src"; then
            dbl_log "ERROR: failed to install drop-in for $unit"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
    done
    gen_src="$PKG_DIR/config/system-generators-noop.sh"
    [ -f "$gen_src" ] || {
        dbl_log "ERROR: missing no-op generator source"
        restore_all >/dev/null 2>&1 || true
        return 1
    }
    for gen in $GENERATORS; do
        target=$(dbl_rpath "/lib/systemd/system-generators/$gen")
        key="gen-$gen"
        if [ ! -e "$target" ]; then
            dbl_log "generator absent; skipped $gen"
            continue
        fi
        if [ -L "$target" ] || [ ! -f "$target" ]; then
            dbl_log "ERROR: generator is not a regular file: $target"
            restore_all >/dev/null 2>&1 || true
            return 1
        fi
        if [ ! -f "$DBL_SNAP/$key.kind" ]; then
            want=$(expected_generator_sha "$gen") || {
                dbl_log "ERROR: no pin for generator $gen"
                restore_all >/dev/null 2>&1 || true
                return 1
            }
            cur=$(dbl_sha_file "$target") || {
                dbl_log "ERROR: cannot hash generator $target"
                restore_all >/dev/null 2>&1 || true
                return 1
            }
            if [ "$cur" != "$want" ]; then
                dbl_log "ERROR: generator hash mismatch for $gen (want $want got $cur)"
                restore_all >/dev/null 2>&1 || true
                return 1
            fi
        fi
        if ! dbl_apply_file "$key" "$target" "$gen_src" 755 0 0; then
            dbl_log "ERROR: failed to replace generator $gen"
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
