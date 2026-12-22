#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# TARGET: AU Linux Gen5W 260319 head unit, run as root by hudnav-premount.service
# at every boot, BEFORE carplay_iAP2.service and ApplicationLauncher.service.
#
# What this changes: only bind mounts of the two patched, DT_NEEDED-carrying copies
# over /app/bin/AppProjection and /app/bin/iAP2Service-2.0. It NEVER writes to /,
# NEVER uses /etc/ld.so.preload, and NEVER restarts a service or kills a process.
# Because the mounts are in place before the vendor units start, they exec the
# patched copies directly: a phone already plugged in at boot keeps its session.
#
# Fail closed: ANY check failure logs REFUSE, makes no mount (or rolls back a
# partial mount), leaves the stock binaries in place and exits 0 so the boot
# continues normally. The boot script (hudnav-aa-boot.sh) only starts hudnavd
# afterwards; it no longer calls aa-session.sh / cp-session.sh at boot.
#
# Kill switches (all must be considered):
#   /rw_data/hudnav/enabled        master; absent -> stock boot
#   /rw_data/hudnav/aa-nav-enable  AA overlay; absent -> stock AppProjection
#   /rw_data/hudnav/cp-enabled     CarPlay overlay; absent -> stock iAP2Service
#   /rw_data/hudnav/cp-focus-enable  CarPlay always takes the screen (WIP; car-tested once); it lives in aa_shim.so,
#                                  so it also needs the AA overlay (AppProjection copy) mounted
# The helper gate /rw_data/hudnav/cp-rg-enable is created here for the CP library
# (and removed on rollback); aa-nav-enable is pre-existing and is never removed.
#
# Boot-time cost (2026-11-29): this unit is on the HMI critical path. Hashing the
# kit (~7 MB) plus both stock targets (~6 MB) from a cold eMMC took ~2 s on the
# car's 1.3 GHz Atom and delayed ApplicationLauncher by ~2.5 s. So after one FULL
# verification succeeds, a stat stamp (size, mtime, ctime, inode, device of every
# SUMS-listed kit file, both SHA256SUMS files, both stock targets, plus both pins) is written
# to $STAMP. On later boots an IDENTICAL stamp skips the sha256 work; any
# difference, a missing stamp or a missing stat tool falls back to the full check.
# hudnav-aa-boot.sh re-hashes the whole kit after the UI is up and deletes the
# stamp on any mismatch, so the next boot runs the full check (and refuses).
#
# Test hooks: HUDNAV_ROOT (fake root), HUDNAV_PATH_PREPEND (fake tools),
# HUDNAV_PIN_AP / HUDNAV_PIN_CP (stock hashes), HUDNAV_TEST_MOUNT_FAIL (simulate
# the CP mount failing, to exercise rollback).
set -u
PATH="${HUDNAV_PATH_PREPEND:+$HUDNAV_PATH_PREPEND:}/bin:/sbin:/usr/bin:/usr/sbin"
R="${HUDNAV_ROOT:-}"
KIT="$R/rw_data/hudnav"
BIN="$KIT/bin"
PRE="$R/etc/ld.so.preload"
MOUNTS="$R/proc/mounts"
LOG="$KIT/premount.log"
ENABLED="$KIT/enabled"

AP="$R/app/bin/AppProjection"
AP_COPY="$BIN/AppProjection.aa"
AP_SO="$BIN/aa_shim.so"
AP_SUMS="$BIN/SHA256SUMS"
AP_SWITCH="$KIT/aa-nav-enable"
AP_PIN="${HUDNAV_PIN_AP:-726c69ce627e9183771d11bdfac9acf9d92286a9b6c1a0d88bfbd6b5ac5a7d50}"

CP="$R/app/bin/iAP2Service-2.0"
CP_COPY="$BIN/iAP2Service-2.0.cp"
CP_SO="$BIN/cp_rg.so"
CP_SUMS="$BIN/SHA256SUMS.cp"
CP_SWITCH="$KIT/cp-enabled"
FOCUS_SWITCH="$KIT/cp-focus-enable"
CP_GATE="$KIT/cp-rg-enable"
CP_PIN="${HUDNAV_PIN_CP:-e663d5129177a8bd241cb875e36ec5e507d39a2c8111216acafc272bdc3fa88b}"

STAMP="$KIT/premount.stamp"
FAST=0
AP_NOW=""; CP_NOW=""

shaof() { sha256sum "$1" 2>/dev/null | cut -d' ' -f1; }

# Files named in a SHA256SUMS file (second field), one per line.
sums_files() { while read -r h f; do [ -n "$f" ] && printf '%s\n' "${f#\*}"; done < "$1"; }

# The stamp is two stat listings. Each prints nothing (=> no fast path) if any
# file cannot be stat'ed. stamp_stock MUST run before any bind mount: after it,
# the stock targets would show the patched copies. stamp_kit stats only files in
# $BIN (bind-mount sources, never targets), so it is valid at any time.
# Process starts are expensive on the car (~20 ms each idle, more during boot;
# measured 2026-11-29), and this script is on the HMI critical path, so each
# helper below starts as few external programs as possible: one stat per listing
# (stock, kit), one chsmack per overlay, and the log written once at exit.
stamp_stock() {
    command -v stat >/dev/null 2>&1 || return 1
    printf 'v1 pins %s %s\n' "$AP_PIN" "$CP_PIN"
    stat -c 'stock %n %s %Y %Z %i %d' "$AP" "$CP" 2>/dev/null || return 1
}
stamp_kit() {
    command -v stat >/dev/null 2>&1 || return 1
    set --
    for f in SHA256SUMS SHA256SUMS.cp $(sums_files "$AP_SUMS") $(sums_files "$CP_SUMS"); do
        set -- "$@" "$BIN/$f"
    done
    stat -c 'kit %n %s %Y %Z %i %d' "$@" 2>/dev/null || return 1
}

# Buffered: lines are collected and appended (dated, trimmed to 200) once, on exit.
LOGBUF=""
log() { LOGBUF="$LOGBUF$*
"; }
flush_log() {
    [ -d "$KIT" ] && [ -n "$LOGBUF" ] || return 0
    d=$(date)
    while IFS= read -r l; do
        [ -n "$l" ] && printf '%s %s\n' "$d" "$l"
    done >> "$LOG" 2>/dev/null <<EOF
$LOGBUF
EOF
    LOGBUF=""
    t="$LOG.tmp"
    if tail -n 200 "$LOG" > "$t" 2>/dev/null; then mv "$t" "$LOG" 2>/dev/null; else rm -f "$t"; fi
}
trap flush_log EXIT
# A signal (e.g. a systemd start timeout) skips the EXIT trap in sh: flush, then exit.
trap 'flush_log; exit 1' TERM INT

# File contents without starting cat (used inside $(...); trailing newline dropped).
read_file() {
    [ -r "$1" ] || return 0
    sep=""
    while IFS= read -r l; do printf '%s%s' "$sep" "$l"; sep='
'; done < "$1"
}

# execute="..." label of PATH from multi-line chsmack output $2 (no subprocess).
smack_exec_of() {
    want=$1; v=""
    while IFS= read -r l; do
        [ "${l%% *}" = "$want" ] || continue
        case "$l" in *' execute="'*) v=${l#*' execute="'}; v=${v%%\"*} ;; esac
    done <<EOF
$2
EOF
    SMACK_EXEC=$v
}

# A line in proc/mounts whose SECOND field is exactly the target path.
bound() {
    [ -r "$MOUNTS" ] || return 1
    while read -r dev mp rest; do
        [ "$mp" = "$1" ] && return 0
    done < "$MOUNTS"
    return 1
}

# Same exec-label rule as aa-session.sh / cp-session.sh: label the copy from the
# real binary so SMACK does not reject the exec at mount time.
label_copy() {
    target=$1; copy=$2; label=""; cur=""
    if command -v chsmack >/dev/null 2>&1; then
        # One chsmack for both files; parsed in-shell.
        out=$(chsmack "$target" "$copy" 2>/dev/null)
        smack_exec_of "$target" "$out"; label=$SMACK_EXEC
        smack_exec_of "$copy" "$out"; cur=$SMACK_EXEC
    elif command -v getfattr >/dev/null 2>&1; then
        label=$(getfattr -n security.SMACK64EXEC --only-values "$target" 2>/dev/null | head -1)
        cur=$(getfattr -n security.SMACK64EXEC --only-values "$copy" 2>/dev/null | head -1)
    fi
    if [ -z "$label" ]; then
        log "no exec label readable on $target; defaulting to App::projection"
        label=App::projection
    fi
    # Idempotent: re-setting the same label still bumps the copy's ctime, which
    # would invalidate the stat stamp on every boot.
    [ "$cur" = "$label" ] && return 0
    if command -v chsmack >/dev/null 2>&1; then
        chsmack -e "$label" "$copy" || return 1
    elif command -v setfattr >/dev/null 2>&1; then
        setfattr -n security.SMACK64EXEC -v "$label" "$copy" || return 1
    else
        log "REFUSE: no chsmack or setfattr available to label $copy"
        return 1
    fi
}

undo_mount() {
    target=$1; gate=$2; name=$3
    if umount "$target" 2>/dev/null || umount -l "$target" 2>/dev/null; then
        log "$name: rollback umount ok"
    else
        log "$name: rollback umount FAILED"
    fi
    [ -z "$gate" ] || rm -f "$gate"
    if bound "$target"; then log "$name: STILL bind-mounted after rollback"; else log "$name: stock restored after rollback"; fi
}

# mount_one NAME TARGET COPY PIN GATE
# GATE is empty when no gate file is created by this script (AA), otherwise it is
# the gate we own and must remove on failure (CP).
mount_one() {
    name=$1; target=$2; copy=$3; pin=$4; gate=$5
    if bound "$target"; then
        log "$name: already bind-mounted; nothing to do"
        return 0
    fi
    if [ "$FAST" = 1 ]; then
        log "$name: stock target unchanged since last full verify (stat stamp; not re-hashed)"
    else
        if [ "$name" = AA ]; then now=$AP_NOW; else now=$CP_NOW; fi
        if [ "$now" != "$pin" ]; then
            log "REFUSE: $target sha256 $now != stock pin $pin"
            return 1
        fi
    fi
    if ! label_copy "$target" "$copy"; then
        log "REFUSE: could not label $copy"
        return 1
    fi
    if [ -n "$gate" ]; then
        if ! : > "$gate"; then
            log "REFUSE: could not create $gate"
            return 1
        fi
    fi
    if [ "$name" = CP ] && [ "${HUDNAV_TEST_MOUNT_FAIL:-}" = 1 ]; then
        [ -z "$gate" ] || rm -f "$gate"
        log "REFUSE: test-induced mount failure for $name"
        return 1
    fi
    if ! mount --bind "$copy" "$target" 2>/dev/null; then
        [ -z "$gate" ] || rm -f "$gate"
        log "REFUSE: mount --bind $copy $target failed"
        return 1
    fi
    if ! bound "$target"; then
        [ -z "$gate" ] || rm -f "$gate"
        umount "$target" 2>/dev/null || umount -l "$target" 2>/dev/null || true
        log "REFUSE: bind mount for $name not visible in $MOUNTS"
        return 1
    fi
    log "$name: bind mount verified in proc/mounts"
    return 0
}

log "premount: start"
[ -f "$ENABLED" ] || { log "not enabled ($ENABLED absent): stock boot"; exit 0; }
[ ! -e "$PRE" ] || { log "REFUSE: $PRE exists"; exit 0; }

missing=0
for f in AppProjection.aa aa_shim.so SHA256SUMS iAP2Service-2.0.cp cp_rg.so SHA256SUMS.cp; do
    [ -f "$BIN/$f" ] || { log "REFUSE: missing $BIN/$f"; missing=1; }
done
[ "$missing" = 0 ] || exit 0

# Stock part taken now, before any mount. Empty when any stat failed.
snap_stock=$(stamp_stock) || snap_stock=""
snap_kit=$(stamp_kit) || snap_kit=""
if [ -n "$snap_stock" ] && [ -n "$snap_kit" ] && [ -f "$STAMP" ] &&
   [ "$snap_stock
$snap_kit" = "$(read_file "$STAMP")" ]; then
    FAST=1
    log "premount: enabled, no preload, kit unchanged since last full verify (stat stamp; full hash runs later in hudnav-aa-boot)"
else
    rm -f "$STAMP"
    chk=$( (cd "$BIN" && sha256sum -c SHA256SUMS 2>&1) ) || { log "REFUSE: SHA256SUMS failed: $chk"; exit 0; }
    chk=$( (cd "$BIN" && sha256sum -c SHA256SUMS.cp 2>&1) ) || { log "REFUSE: SHA256SUMS.cp failed: $chk"; exit 0; }
    log "premount: enabled, no preload, kit verified (full sha256)"
    # Hash both stock targets once, here, while neither is bind-mounted.
    # (An already-bound target hashes as the patched copy; mount_one skips it.)
    AP_NOW=$(shaof "$AP"); CP_NOW=$(shaof "$CP")
fi

# Record the stamp only after a FULL verification of the kit AND of BOTH stock
# targets it covers, so a later fast boot never trusts an unhashed file. The kit
# part is re-stat'ed here, AFTER labelling (a first-time label changes ctime); it
# must still match what was hashed except for ctime. The relabel only moves ctime
# on the two patched copies, but ctime is ignored for every kit line here (accepted:
# a ctime-only change during this window still stamps; the late re-hash in
# hudnav-aa-boot.sh catches any content change after the UI is up).
write_stamp() {
    [ "$FAST" = 0 ] && [ -n "$snap_stock" ] && [ -n "$snap_kit" ] || return 0
    [ "$AP_NOW" = "$AP_PIN" ] && [ "$CP_NOW" = "$CP_PIN" ] || return 0
    kit_after=$(stamp_kit) || return 0
    [ "$(printf '%s\n' "$snap_kit" | cut -d' ' -f1-4,6-)" = \
      "$(printf '%s\n' "$kit_after" | cut -d' ' -f1-4,6-)" ] || return 0
    if printf '%s\n%s\n' "$snap_stock" "$kit_after" > "$STAMP.tmp" 2>/dev/null &&
       mv "$STAMP.tmp" "$STAMP" 2>/dev/null; then
        log "premount: stat stamp recorded for fast boots"
    else
        rm -f "$STAMP.tmp"
    fi
}

want_aa=0; want_cp=0
[ -f "$AP_SWITCH" ] && want_aa=1
# aa_shim.so keeps its AA navigation interposers off without aa-nav-enable, so mounting the copy
# for CarPlay focus alone changes nothing for Android Auto.
[ -f "$FOCUS_SWITCH" ] && want_aa=1
[ -f "$CP_SWITCH" ] && want_cp=1
if [ "$want_aa" = 0 ] && [ "$want_cp" = 0 ]; then
    write_stamp
    log "no aa-nav-enable, cp-focus-enable or cp-enabled: stock boot"
    exit 0
fi
if [ "$want_aa" = 1 ] && [ ! -f "$AP" ]; then log "REFUSE: $AP missing"; exit 0; fi
if [ "$want_cp" = 1 ] && [ ! -f "$CP" ]; then log "REFUSE: $CP missing"; exit 0; fi

aa_done=0
if [ "$want_aa" = 1 ]; then
    if mount_one AA "$AP" "$AP_COPY" "$AP_PIN" ""; then aa_done=1
    else log "premount: aborted before CarPlay; stock binaries left"; exit 0; fi
fi
if [ "$want_cp" = 1 ]; then
    if ! mount_one CP "$CP" "$CP_COPY" "$CP_PIN" "$CP_GATE"; then
        [ "$aa_done" = 1 ] && undo_mount "$AP" "" AA
        log "premount: aborted after rollback; stock binaries left"
        exit 0
    fi
fi
write_stamp
log "premount: done (AA=$want_aa CP=$want_cp) - no service restarted"
exit 0
