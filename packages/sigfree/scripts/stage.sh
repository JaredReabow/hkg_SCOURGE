#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L EU 260128
# Stage the protected sigfree platform package and, when present, the SCOURGE
# manager/terminal binaries and units. This is a package-only stage; it does
# not install the Unsigned V0.3 MICOM broker or log collector.
#
# Expected layout (compose builds it):
#   stage.sh
#   manifest.md5
#   payload/bin/{scourge-pkg,scourged,scourge-term,scourge-launch}
#   payload/update_gates.json
#   payload/systemd/{scourged,scourge-term}.service
set -eu
HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
OUT="${SIGFREE_RESULT:-$HERE/run_stuff_result.txt}"
RW_BASE="${SCOURGE_RW_BASE:-${COMBO_RW_DIR:-/rw_data}}"
RW_DIR="$RW_BASE/scourge"
BIN_DIR="${SCOURGE_BIN_DIR:-/app/share/scourge/bin}"
ETC_DIR="${SCOURGE_ETC_DIR:-/etc/systemd/system}"
SCOURGE_ROOT="${SCOURGE_ROOT:-$RW_DIR}"
export SCOURGE_ROOT
export SCOURGE_FS_ROOT="${SCOURGE_FS_ROOT:-/}"
log() { printf '%s\n' "$*" >> "$HERE/install.log" 2>/dev/null || true; }
fail() {
    printf 'status=FAIL\nerror=%s\n' "$*" > "$OUT"
    log "FAIL: $*"
    exit 1
}

command -v md5sum >/dev/null 2>&1 || fail md5sum_missing
[ -f "$HERE/manifest.md5" ] || fail manifest_missing
(cd "$HERE" && md5sum -c manifest.md5 >/dev/null) || fail manifest_verify

PKG="$HERE/payload/bin/scourge-pkg"
[ -x "$PKG" ] || chmod 0755 "$PKG" 2>/dev/null || true
[ -f "$PKG" ] || fail scourge_pkg_missing

# Install the manager and terminal next to package state. The rootfs is ro on
# normal boots; remount only while writing /etc, then put it back.
RO_WAS=0
if grep -q ' / .* ro[, ]' /proc/mounts 2>/dev/null; then
    RO_WAS=1
    mount -o remount,rw / >>"$HERE/install.log" 2>&1 || fail remount_rw
fi
restore_ro() {
    [ "$RO_WAS" = 1 ] && mount -o remount,ro / >>"$HERE/install.log" 2>&1 || true
}
trap restore_ro EXIT

mkdir -p "$BIN_DIR" "$ETC_DIR" || fail install_dirs
# WS1a: the fixed units exec scourge-launch <role>, so a stage without the
# launcher would install units that cannot start. Check it before touching a
# unit file, not after the enable.
[ -f "$HERE/payload/bin/scourge-launch" ] || fail launcher_missing
LABEL=$(cat /proc/self/attr/current 2>/dev/null | tr -d '\r\n')
for bin in scourge-pkg scourged scourge-term scourge-launch; do
    src="$HERE/payload/bin/$bin"
    [ -f "$src" ] || continue
    cp -f "$src" "$BIN_DIR/$bin" || fail "copy_$bin"
    chmod 0755 "$BIN_DIR/$bin" || true
    [ -z "$LABEL" ] || chsmack -e "$LABEL" "$BIN_DIR/$bin" 2>/dev/null || true
done
[ -x "$BIN_DIR/scourge-pkg" ] || fail manager_not_installed
[ -x "$BIN_DIR/scourge-launch" ] || fail launcher_not_installed
# The units about to be installed resolve their binary through the selector;
# re-read the staged unit so a launcher-less unit can never be enabled.
for unit in scourged.service scourge-term.service; do
    [ -f "$HERE/payload/systemd/$unit" ] || continue
    grep -q '^ExecStart=/app/share/scourge/bin/scourge-launch ' \
        "$HERE/payload/systemd/$unit" || fail "unit_${unit}_needs_launcher"
done
if [ -f "$HERE/payload/update_gates.json" ]; then
    cp -f "$HERE/payload/update_gates.json" "$BIN_DIR/../update_gates.json" || fail copy_update_gates
fi

for unit in scourged.service scourge-term.service; do
    [ -f "$HERE/payload/systemd/$unit" ] || continue
    cp -f "$HERE/payload/systemd/$unit" "$ETC_DIR/$unit" || fail "unit_$unit"
done

if [ "${SCOURGE_NO_SYSTEMD:-0}" = 1 ]; then
    service_state="no-systemd"
elif command -v systemctl >/dev/null 2>&1; then
    systemctl daemon-reload >>"$HERE/install.log" 2>&1 || true
    systemctl enable scourged.service >>"$HERE/install.log" 2>&1 || true
    systemctl enable scourge-term.service >>"$HERE/install.log" 2>&1 || true
    systemctl restart scourged.service >>"$HERE/install.log" 2>&1 || true
    systemctl restart scourge-term.service >>"$HERE/install.log" 2>&1 || true
    service_state="systemd"
else
    service_state="no-systemd"
fi
restore_ro
trap - EXIT

GATES="$HERE/payload/update_gates.json"
GATES_ARG=""
[ ! -f "$GATES" ] || GATES_ARG="--gates $GATES"
# shellcheck disable=SC2086
if ! "$BIN_DIR/scourge-pkg" apply-builtin sigfree --approve $GATES_ARG \
        > "$HERE/sigfree_result.json" 2>&1; then
    cat "$HERE/sigfree_result.json" >> "$HERE/install.log" 2>/dev/null || true
    fail sigfree_apply
fi

PKG_SHA=$(sha256sum "$BIN_DIR/scourge-pkg" 2>/dev/null | cut -d' ' -f1)
{
    printf 'status=OK\n'
    printf 'package=sigfree\n'
    printf 'manager=%s\n' "$BIN_DIR/scourge-pkg"
    printf 'manager_sha256=%s\n' "$PKG_SHA"
    printf 'launcher=%s\n' "$BIN_DIR/scourge-launch"
    printf 'services=%s\n' "$service_state"
    printf 'note=protected platform package; no uninstall\n'
} > "$OUT"
log "status=OK manager_sha256=$PKG_SHA"
