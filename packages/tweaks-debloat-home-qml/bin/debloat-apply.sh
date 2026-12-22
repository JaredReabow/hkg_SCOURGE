#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Apply/restore the Tier-1 Home QML loading tweaks using first-party pattern
# filters:
#   - async off-screen Home advanced pages, margin 0 and no eager page-2 jump
#   - asynchronous: true on the four Home widget Loaders
#   - optional skip-confirm retry cadence when /rw_data/ioniqapp QML exists
# Each original file is snapshotted with exact bytes, mode, owner and xattrs.
set -u
PLUGIN=home-qml
SELF=$0
ROOT_PREFIX=${DEBLOAT_ROOT:-}
case "$ROOT_PREFIX" in
    /|"") ROOT_PREFIX= ;;
    */) ROOT_PREFIX=${ROOT_PREFIX%/} ;;
esac
LIB=${DEBLOAT_LIB:-${ROOT_PREFIX}/app/share/scourge/packages/tweaks-core/lib/debloat-lib.sh}
[ -r "$LIB" ] || { echo "debloat-home-qml: shared lib missing: $LIB" >&2; exit 1; }
. "$LIB"

HERE=${SELF%/*}
[ -n "$HERE" ] || HERE=.
PKG_DIR=$(CDPATH= cd -- "$HERE/.." 2>/dev/null && pwd) || PKG_DIR=$HERE

MAIN=$(dbl_rpath /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml)
WIDGET=$(dbl_rpath /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Screen_HomeScreen_Widget_Advanced.qml)
APP_MAIN=$(dbl_rpath /rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml)
CONFIRM_PROFILE=$(dbl_rpath /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm_Profile.qml)
CONFIRM=$(dbl_rpath /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm.qml)
MARK_MAIN='// SCOURGE_DEBLOAT_HOME_QML_MARKER'
MARK_CONFIRM='// SCOURGE_DEBLOAT_CONFIRM_MARKER'

make_work() {
    dbl_work_file "$1" >/dev/null 2>&1 || return 1
    [ -d "$DBL_STATE/work" ] || return 1
    printf '%s\n' "$DBL_STATE/work/$1"
}

transform_main_qml() {
    src=$1
    dst=$2
    sed \
        -e 's/^\([[:space:]]*\)displayMarginBeginning: homepage\.width\*(totalPagesNormalMode + 1)$/\1displayMarginBeginning: 0/' \
        -e 's/^\([[:space:]]*\)\/\/[[:space:]]*asynchronous: AppHomeModel\.currentHomeAdvancedPageIdx == index || index == 0 ? false : true;$/\1asynchronous: (index !== 0 \&\& AppHomeModel.currentHomeAdvancedPageIdx !== index)/' \
        -e 's/^\([[:space:]]*\)homepage\.positionViewAtIndex(2,ListView\.Beginning)$/\1\/\/ SCOURGE debloat: no eager page-2 pre-jump at boot/' \
        "$src" > "$dst" 2>/dev/null || return 1
    grep -q 'displayMarginBeginning: 0' "$dst" 2>/dev/null || return 1
    grep -q 'asynchronous: (index !== 0 && AppHomeModel.currentHomeAdvancedPageIdx !== index)' "$dst" 2>/dev/null || return 1
    grep -q 'no eager page-2 pre-jump at boot' "$dst" 2>/dev/null || return 1
    printf '\n%s\n' "$MARK_MAIN" >> "$dst" 2>/dev/null || return 1
    return 0
}

transform_widget_qml() {
    src=$1
    dst=$2
    : > "$dst" 2>/dev/null || return 1
    count=0
    while IFS= read -r line || [ -n "$line" ]; do
        trimmed=${line#"${line%%[![:space:]]*}"}
        prefix=${line%"$trimmed"}
        case "$trimmed" in
            "id: loadMap"|"id: load"|"id: evLoader"|"id: loaderAvwidget")
                printf '%s\n%sasynchronous: true\n' "$line" "$prefix" >> "$dst" || return 1
                count=$((count + 1))
                ;;
            *)
                printf '%s\n' "$line" >> "$dst" || return 1
                ;;
        esac
    done < "$src"
    [ "$count" -eq 4 ] || return 1
    printf '\n%s\n' "$MARK_MAIN" >> "$dst" 2>/dev/null || return 1
    return 0
}

transform_confirm_qml() {
    src=$1
    dst=$2
    sed \
        -e 's/interval: 150/interval: 50/g' \
        -e 's/ticks === 10 || ticks === 16 || ticks === 22 || ticks === 30/(ticks >= 7 \&\& ticks % 2 === 0)/g' \
        -e 's/ticks >= 34/ticks >= 90/g' \
        "$src" > "$dst" 2>/dev/null || return 1
    grep -q 'interval: 50' "$dst" 2>/dev/null || return 1
    grep -q '(ticks >= 7 && ticks % 2 === 0)' "$dst" 2>/dev/null || return 1
    grep -q 'ticks >= 90' "$dst" 2>/dev/null || return 1
    printf '\n%s\n' "$MARK_CONFIRM" >> "$dst" 2>/dev/null || return 1
    return 0
}

gate_marker_absent() {
    ! grep -Fq "$2" "$1" 2>/dev/null
}

qml_source_for() {
    # Build transformed output from the snapshot original when retrying a
    # partial enable, so an already-marked target is repaired rather than
    # refused (and never re-transformed from our own output).
    key=$1
    target=$2
    src=$target
    if [ -f "$DBL_SNAP/$key.kind" ]; then
        kind=$(cat "$DBL_SNAP/$key.kind" 2>/dev/null)
        if [ "$kind" = file ] && [ -f "$DBL_SNAP/$key.orig" ]; then
            src="$DBL_SNAP/$key.orig"
        fi
    fi
    printf '%s\n' "$src"
}

apply_main_like() {
    key=$1
    target=$2
    label=$3
    out=$(make_work "$key.qml") || return 1
    if grep -Fq "$MARK_MAIN" "$target" 2>/dev/null &&
       [ ! -f "$DBL_SNAP/$key.kind" ]; then
        dbl_log "ERROR: $label already carries $MARK_MAIN without a snapshot"
        return 1
    fi
    src=$(qml_source_for "$key" "$target") || { rm -f "$out"; return 1; }
    transform_main_qml "$src" "$out" || {
        dbl_log "ERROR: $label did not match expected stock QML patterns"
        rm -f "$out"; return 1;
    }
    dbl_apply_file "$key" "$target" "$out" 644 0 0 || { rm -f "$out"; return 1; }
    rm -f "$out" 2>/dev/null || true
    return 0
}

apply_widget() {
    target=$1
    out=$(make_work widget.qml) || return 1
    if grep -Fq "$MARK_MAIN" "$target" 2>/dev/null &&
       [ ! -f "$DBL_SNAP/qml-widget.kind" ]; then
        dbl_log "ERROR: widget QML already carries marker without a snapshot"
        return 1
    fi
    src=$(qml_source_for qml-widget "$target") || { rm -f "$out"; return 1; }
    transform_widget_qml "$src" "$out" || {
        dbl_log "ERROR: widget QML did not match the expected four Loader ids"
        rm -f "$out"; return 1;
    }
    dbl_apply_file qml-widget "$target" "$out" 644 0 0 || { rm -f "$out"; return 1; }
    rm -f "$out" 2>/dev/null || true
    return 0
}

apply_confirm() {
    key=$1
    target=$2
    out=$(make_work "$key.qml") || return 1
    if grep -Fq "$MARK_CONFIRM" "$target" 2>/dev/null &&
       [ ! -f "$DBL_SNAP/$key.kind" ]; then
        dbl_log "ERROR: confirm QML already carries marker without a snapshot"
        return 1
    fi
    src=$(qml_source_for "$key" "$target") || { rm -f "$out"; return 1; }
    transform_confirm_qml "$src" "$out" || {
        dbl_log "ERROR: confirm QML did not match expected retry cadence patterns: $target"
        rm -f "$out"; return 1;
    }
    dbl_apply_file "$key" "$target" "$out" 644 0 0 || { rm -f "$out"; return 1; }
    rm -f "$out" 2>/dev/null || true
    return 0
}

restore_all() {
    rc=0
    dbl_restore_one qml-main "$MAIN" || rc=1
    dbl_restore_one qml-widget "$WIDGET" || rc=1
    dbl_restore_one qml-ioniq-main "$APP_MAIN" || rc=1
    dbl_restore_one qml-confirm-profile "$CONFIRM_PROFILE" || rc=1
    dbl_restore_one qml-confirm "$CONFIRM" || rc=1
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
    [ -f "$MAIN" ] && [ ! -L "$MAIN" ] || { dbl_log "ERROR: Home advanced QML missing or symlink"; return 1; }
    [ -f "$WIDGET" ] && [ ! -L "$WIDGET" ] || { dbl_log "ERROR: Home widget QML missing or symlink"; return 1; }
    if ! apply_main_like qml-main "$MAIN" "Home advanced QML"; then
        restore_all >/dev/null 2>&1 || true; return 1
    fi
    if ! apply_widget "$WIDGET"; then
        restore_all >/dev/null 2>&1 || true; return 1
    fi
    if [ -e "$APP_MAIN" ]; then
        if [ ! -f "$APP_MAIN" ] || [ -L "$APP_MAIN" ] || ! apply_main_like qml-ioniq-main "$APP_MAIN" "ioniqapp Home advanced QML"; then
            dbl_log "ERROR: optional ioniqapp Home QML failed"
            restore_all >/dev/null 2>&1 || true; return 1
        fi
    else
        dbl_log "optional ioniqapp main QML absent; skipped"
    fi
    if [ -e "$CONFIRM_PROFILE" ]; then
        if [ ! -f "$CONFIRM_PROFILE" ] || [ -L "$CONFIRM_PROFILE" ] || ! apply_confirm qml-confirm-profile "$CONFIRM_PROFILE"; then
            dbl_log "ERROR: optional Confirm_Profile QML failed"
            restore_all >/dev/null 2>&1 || true; return 1
        fi
    else
        dbl_log "optional Confirm_Profile QML absent; skipped"
    fi
    if [ -e "$CONFIRM" ]; then
        if [ ! -f "$CONFIRM" ] || [ -L "$CONFIRM" ] || ! apply_confirm qml-confirm "$CONFIRM"; then
            dbl_log "ERROR: optional Confirm QML failed"
            restore_all >/dev/null 2>&1 || true; return 1
        fi
    else
        dbl_log "optional Confirm QML absent; skipped"
    fi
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
