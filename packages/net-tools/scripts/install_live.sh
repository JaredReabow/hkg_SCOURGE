#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Gen5W_L EU 260128, x86_64, BusyBox ash
#
# install_live.sh — expose scp, sftp and wget on the head unit.
#
# This is the legacy live lane, not a schema-2 manager package: the manager
# only lets a package write its own namespaces, so it cannot create
# /usr/bin or /usr/libexec executables. See README.md "Why not a manager
# package". Nothing here starts, stops or reconfigures a service.
#
# Run as root on the car from a staged payload directory:
#   sh install_live.sh
# Test on a host into a throwaway tree:
#   DESTDIR=/tmp/root sh install_live.sh
set -eu

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
DESTDIR=${DESTDIR:-}
ROOT=${DESTDIR:-/}
PKG=/app/share/scourge/packages/net-tools
STATE="$ROOT$PKG"
LOG=""
ROOT_WAS_RO=0
ACTIVE=0
LABEL_COPIES=0

log() {
    printf '%s\n' "$*"
    [ -z "$LOG" ] || printf '%s\n' "$*" >> "$LOG"
}

die() {
    log "ERROR: $*"
    exit 1
}

remount_ro() {
    tries=0
    while [ "$tries" -lt 5 ]; do
        sync
        # Never redirect this to the rootfs log: an open write handle on /
        # would make the remount itself fail with EBUSY.
        if mount -o remount,ro / >/dev/null 2>&1; then
            return 0
        fi
        tries=$((tries + 1))
        sleep 1
    done
    return 1
}

cleanup() {
    [ "$ACTIVE" = 1 ] || return 0
    ACTIVE=0
    if [ -z "$DESTDIR" ] && [ "$ROOT_WAS_RO" = 1 ]; then
        ROOT_WAS_RO=0
        remount_ro || \
            printf '%s\n' "WARNING: could not restore the read-only root mount"
    fi
}

[ "$(uname -m)" = "x86_64" ] || die "this payload is x86_64 only"
if [ -z "$DESTDIR" ] && [ "$(id -u)" != 0 ]; then
    die "run install_live.sh as root on the head unit"
fi
if [ -z "$DESTDIR" ] && [ ! -x /rw_data/wifi/bin/dropbearmulti ]; then
    die "the wifi core is missing /rw_data/wifi/bin/dropbearmulti"
fi

[ -d "$HERE/bin" ] || die "missing $HERE/bin; run scripts/build_payload.sh first"
[ -f "$HERE/sha256sums" ] || die "missing $HERE/sha256sums"
( cd "$HERE" && sha256sum -c sha256sums >/dev/null 2>&1 ) || \
    die "payload hash gate failed; re-stage the bundle"
log "payload hash gate: OK"

log "== net-tools live install $(date -u +%Y-%m-%dT%H:%M:%SZ)"
log "payload: $HERE"
log "destination root: ${DESTDIR:-/}"

# Refuse to overwrite a file this package does not own. On a re-run or
# upgrade, the recorded installed hash is the proof of ownership.
existing_ok() {
    dest=$1
    new_sha=$2
    rel=${dest#"$ROOT"}
    rel=${rel#/}
    rel=${rel#/}
    if [ -L "$dest" ]; then
        log "ERROR: refusing symlink destination $dest"
        return 1
    fi
    [ -e "$dest" ] || return 0
    got=$(sha256sum "$dest" | cut -d' ' -f1)
    [ "$got" = "$new_sha" ] && return 0
    if [ -f "$STATE/installed.sha256" ] && \
        grep -q " $rel\$" "$STATE/installed.sha256"; then
        recorded=$(grep " $rel\$" "$STATE/installed.sha256" | cut -d' ' -f1)
        [ "$got" = "$recorded" ] && return 0
    fi
    log "ERROR: refusing to replace $dest (unexpected sha256 $got)"
    return 1
}

sha_of() {
    sha256sum "$1" | cut -d' ' -f1
}

label_copy() {
    src=$1
    dst=$2
    exec_label=${3:-1}
    [ -e "$src" ] || return 0
    for attr in security.SMACK64 security.SMACK64EXEC; do
        [ "$attr" != "security.SMACK64EXEC" ] || [ "$exec_label" = 1 ] || continue
        value=$(getfattr -n "$attr" --only-values "$src" 2>/dev/null || true)
        [ -n "$value" ] || continue
        if setfattr -n "$attr" -v "$value" "$dst" 2>/dev/null; then
            LABEL_COPIES=$((LABEL_COPIES + 1))
            got=$(getfattr -n "$attr" --only-values "$dst" 2>/dev/null || true)
            [ "$got" = "$value" ] || \
                log "WARNING: $attr readback mismatch on ${dst#"$ROOT"}"
        else
            log "WARNING: could not set $attr on ${dst#"$ROOT"}"
        fi
    done
}

# Install the restore trap before the first mount change so a signal or a
# failed mkdir cannot leave / writable. cleanup() is idempotent.
ACTIVE=1
trap cleanup EXIT
trap 'exit 130' INT
trap 'exit 143' TERM

if [ -z "$DESTDIR" ]; then
    opts=$(awk '$2 == "/" { print $4 }' /proc/mounts)
    case ",$opts," in
        *,ro,*)
            log "root is read-only; remounting rw"
            mount -o remount,rw / || die "could not remount / rw"
            ROOT_WAS_RO=1
            ;;
    esac
fi

# Fixed parents must not be symlinks: a symlinked /usr or /app would send
# the copies outside the path the plan/README names.
for dir in "$ROOT/usr" "$ROOT/usr/bin" "$ROOT/usr/libexec" "$ROOT/app" \
    "$ROOT/app/share" "$ROOT/app/share/scourge" \
    "$ROOT/app/share/scourge/packages"; do
    [ ! -L "$dir" ] || die "refusing symlinked parent $dir"
done

# ---- hash-gate every destination before the first payload write ----------
check_one() {
    rel=$1
    src=$2
    existing_ok "$ROOT/$rel" "$(sha_of "$src")" || die "destination gate failed for /$rel"
}
check_one usr/bin/scp "$HERE/wrappers/bin-scp.sh"
check_one usr/bin/dbclient "$HERE/wrappers/bin-dbclient.sh"
check_one usr/bin/sftp "$HERE/wrappers/bin-sftp.sh"
check_one usr/bin/wget "$HERE/wrappers/bin-wget.sh"
check_one usr/libexec/sftp-server "$HERE/wrappers/libexec-sftp-server.sh"
check_one app/share/scourge/packages/net-tools/bin/sftp "$HERE/bin/sftp"
check_one app/share/scourge/packages/net-tools/bin/sftp-server "$HERE/bin/sftp-server"
check_one app/share/scourge/packages/net-tools/bin/ssh "$HERE/bin/ssh"
check_one app/share/scourge/packages/net-tools/bin/wget "$HERE/bin/wget"
check_one app/share/scourge/packages/net-tools/etc/wgetrc "$HERE/wgetrc"
check_one app/share/scourge/packages/net-tools/NOTICE "$HERE/NOTICE"

# The destination gate is read-only; only now create state/log directories.
mkdir -p "$STATE"
LOG="$STATE/install.log"
: >>"$LOG"
log "destination root: ${DESTDIR:-/}"
mkdir -p "$ROOT/usr/bin" "$ROOT/usr/libexec" "$STATE/bin" "$STATE/etc" \
    "$STATE/backup"

backup_one() {
    dest=$1
    [ -e "$dest" ] || return 0
    mkdir -p "$BACKUP_DIR"
    name=$(printf '%s\n' "${dest#"$ROOT"}" | sed 's#^/##; s#/#_#g')
    cp -p "$dest" "$BACKUP_DIR/$name.prior"
}

BACKUP_DIR="$STATE/backup/$(date -u +%Y%m%dT%H%M%SZ)-$$"
put() {
    src=$1
    dest=$2
    mode=$3
    want=$(sha_of "$src")
    if [ -e "$dest" ]; then
        got=$(sha_of "$dest")
        if [ "$got" = "$want" ]; then
            chmod "$mode" "$dest"
            return 0
        fi
        backup_one "$dest"
        cp -f "$src" "$dest" || die "copy failed: ${dest#"$ROOT"}"
    else
        cp "$src" "$dest" || die "copy failed: ${dest#"$ROOT"}"
    fi
    chmod "$mode" "$dest"
    got=$(sha_of "$dest")
    [ "$got" = "$want" ] || die "readback mismatch: ${dest#"$ROOT"}"
}

put "$HERE/bin/sftp" "$STATE/bin/sftp" 755
put "$HERE/bin/sftp-server" "$STATE/bin/sftp-server" 755
put "$HERE/bin/ssh" "$STATE/bin/ssh" 755
put "$HERE/bin/wget" "$STATE/bin/wget" 755
put "$HERE/wgetrc" "$STATE/etc/wgetrc" 644
put "$HERE/NOTICE" "$STATE/NOTICE" 644
put "$HERE/wrappers/bin-scp.sh" "$ROOT/usr/bin/scp" 755
put "$HERE/wrappers/bin-dbclient.sh" "$ROOT/usr/bin/dbclient" 755
put "$HERE/wrappers/bin-sftp.sh" "$ROOT/usr/bin/sftp" 755
put "$HERE/wrappers/bin-wget.sh" "$ROOT/usr/bin/wget" 755
put "$HERE/wrappers/libexec-sftp-server.sh" "$ROOT/usr/libexec/sftp-server" 755

# The wifi core's dropbearmulti is the documented `_` daemon reference; use
# it first, then scourge-shot. If neither carries labels, the files keep the
# label they inherited from the creating shell/directory and we warn.
ref=$ROOT/rw_data/wifi/bin/dropbearmulti
[ -e "$ref" ] || ref=$ROOT/app/share/scourge/packages/scourge-shot/bin/scourge-shot
for dest in "$STATE/bin/sftp" "$STATE/bin/sftp-server" "$STATE/bin/ssh" \
    "$STATE/bin/wget"; do
    label_copy "$ref" "$dest" 1
done
# The /usr/bin and /usr/libexec entries are #!/bin/sh wrappers: label the
# file for read/execute access, but do not give the shell an exec label that
# came from a different binary.
for dest in "$ROOT/usr/bin/scp" "$ROOT/usr/bin/dbclient" \
    "$ROOT/usr/bin/sftp" "$ROOT/usr/bin/wget" \
    "$ROOT/usr/libexec/sftp-server"; do
    label_copy "$ref" "$dest" 0
done
[ "$LABEL_COPIES" -gt 0 ] || \
    log "WARNING: no SMACK labels copied (reference lacks them or setfattr denied)"

# Record exactly what this installer owns, relative to the destination root.
# Write a new record first, then rename it over the old one: a failed record
# must never destroy the previous uninstall list.
RECORD="$STATE/installed.sha256"
RECORD_TMP="$RECORD.new"
rm -f "$RECORD_TMP"
if ! (
    cd "$ROOT"
    sha256sum \
        "usr/bin/scp" "usr/bin/dbclient" "usr/bin/sftp" "usr/bin/wget" \
        "usr/libexec/sftp-server" \
        "${PKG#/}/bin/sftp" "${PKG#/}/bin/sftp-server" \
        "${PKG#/}/bin/ssh" "${PKG#/}/bin/wget" \
        "${PKG#/}/etc/wgetrc" "${PKG#/}/NOTICE" \
        > "$RECORD_TMP"
); then
    rm -f "$RECORD_TMP"
    die "could not write the ownership record"
fi
mv "$RECORD_TMP" "$RECORD"
printf 'version=0.1.0\ninstalled_at=%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)" \
    > "$STATE/installed.meta"

# Keep at most two backup generations; a re-run that copied nothing creates
# none at all.
set -- "$STATE"/backup/*
if [ -e "$1" ]; then
    count=$#
    if [ "$count" -gt 2 ]; then
        for old in $(ls -1d "$STATE"/backup/* | sort | head -n $((count - 2))); do
            rm -rf "$old"
        done
    fi
fi

for cmd in scp dbclient sftp wget; do
    [ -x "$ROOT/usr/bin/$cmd" ] || die "/usr/bin/$cmd is not executable"
done
[ -s "$ROOT/usr/libexec/sftp-server" ] || die "sftp-server wrapper missing"

log "installed: /usr/bin/{scp,dbclient,sftp,wget} /usr/libexec/sftp-server"
log "payload:   $PKG/bin + etc"
log "no service was started, stopped or restarted"
log "verify:    command -v scp sftp wget; sftp -h; wget --version"
