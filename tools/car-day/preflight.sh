#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Read-only car-day preflight. It never writes to the car, never starts or
# stops a service, and never mutates package state. Safe to run repeatedly.
#
# Usage:
#   sh tools/car-day/preflight.sh
#   ssh <car-user>@<car-host> 'sh -s' < tools/car-day/preflight.sh
#
# The SSH target/route is owner-supplied; see docs/23. Do not put owner or LAN
# details in this file.
#
# Environment (all optional):
#   SCOURGE_RW_DATA=/rw_data
#   SCOURGE_MANAGER_URL=http://127.0.0.1:8094
#   SCOURGE_CLI=/app/share/scourge/bin/scourge-pkg
#   SCOURGE_TARGET_ROOT=/app/share/scourge
#   SCOURGE_HOMESCREEN=/app/share/AppHomeScreen/qml_eco3.0
#   SCOURGE_OEM_VALIDATOR=/app/share/scourge/scripts/oem_layout.py
#     Schema validator for oem_layout.json. When unset, the script looks at
#     <target-root>/scripts/oem_layout.py and, when started from a checkout,
#     the repo's packages/manager/scripts/oem_layout.py. Validation is
#     read-only; the validator is never asked to write the capture.
#   SCOURGE_EXPECTED_FIRMWARE=NE_E.EUR.S5W_L.001.001.260128
#     Setting it empty is a FAIL: an unknown firmware string is a stop.
#   SCOURGE_MIN_FREE_MB=512
#   SCOURGE_MIN_FREE_INODES=2000
#
# Exit: 0 when no check failed (warnings and PENDING items allowed), 1 on any
# FAIL. PENDING marks a check that could not run on this side; it is not a
# pass and must be resolved or explicitly accepted in the evidence file.
set -u

RW=${SCOURGE_RW_DATA:-/rw_data}
MGR=${SCOURGE_MANAGER_URL:-http://127.0.0.1:8094}
CLI=${SCOURGE_CLI:-/app/share/scourge/bin/scourge-pkg}
TARGET=${SCOURGE_TARGET_ROOT:-/app/share/scourge}
HOMESCREEN=${SCOURGE_HOMESCREEN:-/app/share/AppHomeScreen/qml_eco3.0}
OEM_VALIDATOR=${SCOURGE_OEM_VALIDATOR:-}
EXPECTED_FIRMWARE=${SCOURGE_EXPECTED_FIRMWARE-NE_E.EUR.S5W_L.001.001.260128}
MIN_FREE_MB=${SCOURGE_MIN_FREE_MB:-512}
MIN_FREE_INODES=${SCOURGE_MIN_FREE_INODES:-2000}

FAILS=0
WARNS=0
PENDING=0

pass() { printf 'PASS %s\n' "$*"; }
warn() { WARNS=$((WARNS + 1)); printf 'WARN %s\n' "$*"; }
pending() { PENDING=$((PENDING + 1)); printf 'PENDING %s\n' "$*"; }
fail() { FAILS=$((FAILS + 1)); printf 'FAIL %s\n' "$*"; }

http_get() {
    _url=$1
    if command -v curl >/dev/null 2>&1; then
        curl -fsS --max-time 5 "$_url" 2>/dev/null
    elif command -v wget >/dev/null 2>&1; then
        wget -q -T 5 -O - "$_url" 2>/dev/null
    elif command -v python3 >/dev/null 2>&1; then
        python3 - "$_url" <<'PY' 2>/dev/null
import sys
import urllib.request
try:
    with urllib.request.urlopen(sys.argv[1], timeout=5) as response:
        sys.stdout.write(response.read().decode("utf-8", "replace"))
except Exception:
    raise SystemExit(1)
PY
    else
        return 127
    fi
}

free_kb() {
    df -Pk "$1" 2>/dev/null | awk 'NR == 2 { print $4 }'
}

free_inodes() {
    df -Pi "$1" 2>/dev/null | awk 'NR == 2 { print $4 }'
}

proc_running() {
    _name=$1
    for _comm in /proc/[0-9]*/comm; do
        [ -r "$_comm" ] || continue
        if [ "$(cat "$_comm" 2>/dev/null)" = "$_name" ]; then
            return 0
        fi
    done
    if command -v ps >/dev/null 2>&1; then
        ps -eo comm= 2>/dev/null |
            awk -v n="$_name" '$1 == n { found = 1 } END { exit(found ? 0 : 1) }'
        return $?
    fi
    return 1
}

hash_file() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" 2>/dev/null | awk '{ print $1 }'
    elif command -v shasum >/dev/null 2>&1; then
        shasum -a 256 "$1" 2>/dev/null | awk '{ print $1 }'
    else
        printf 'unavailable'
    fi
}

find_oem_validator() {
    if [ -n "$OEM_VALIDATOR" ]; then
        [ -r "$OEM_VALIDATOR" ] || return 1
        printf '%s' "$OEM_VALIDATOR"
        return 0
    fi
    if [ -r "$TARGET/scripts/oem_layout.py" ]; then
        printf '%s' "$TARGET/scripts/oem_layout.py"
        return 0
    fi
    if [ -f "$0" ]; then
        _self_dir=$(cd "$(dirname "$0")" 2>/dev/null && pwd) || _self_dir=""
        if [ -n "$_self_dir" ] && \
           [ -r "$_self_dir/../../packages/manager/scripts/oem_layout.py" ]; then
            printf '%s' "$_self_dir/../../packages/manager/scripts/oem_layout.py"
            return 0
        fi
    fi
    return 1
}

printf 'SCOURGE car-day preflight\n'
printf 'rw=%s manager=%s cli=%s\n' "$RW" "$MGR" "$CLI"

# --- host identity ---------------------------------------------------------
if [ "$(id -u 2>/dev/null)" = "0" ]; then
    pass "running as root on the target"
else
    warn "not root; some /rw_data checks may be unreadable"
fi

arch=$(uname -m 2>/dev/null || true)
if [ "$arch" = "x86_64" ]; then
    pass "target architecture: $arch"
else
    fail "target architecture is '$arch', expected x86_64"
fi

# --- firmware and target root ---------------------------------------------
fw=""
for candidate in /etc/version /etc/version.txt; do
    if [ -r "$candidate" ]; then
        fw=$(cat "$candidate" 2>/dev/null)
        break
    fi
done
if [ -z "$EXPECTED_FIRMWARE" ]; then
    fail "SCOURGE_EXPECTED_FIRMWARE is empty; an unknown firmware string is a stop (docs/30 §10)"
elif [ -z "$fw" ]; then
    fail "no readable /etc/version or /etc/version.txt"
else
    case "$fw" in
        *"$EXPECTED_FIRMWARE"*) pass "firmware: $fw" ;;
        *) fail "firmware mismatch: '$fw' does not contain $EXPECTED_FIRMWARE" ;;
    esac
fi

if [ -d "$TARGET" ] && [ -x "$TARGET/bin/scourged" ]; then
    pass "manager target root: $TARGET"
else
    fail "manager target root missing or not executable: $TARGET/bin/scourged"
fi
if [ -d "$HOMESCREEN" ]; then
    pass "HomeScreen adapter root: $HOMESCREEN"
else
    fail "HomeScreen adapter root missing: $HOMESCREEN"
fi
# The five production adapter-host files are platform-owned and image-baked
# (docs/25 §3): a fresh-root V0.8/V0.9 prerequisite, never built or patched by
# this runbook. Presence only; adapter behavior is not validated here.
adapter_host="$HOMESCREEN/component/scourge-adapter"
for name in AdapterRegistry.qml AdapterLayout.qml AdapterLane.qml \
            AdapterTile.qml AdapterPageHost.qml; do
    if [ -f "$adapter_host/$name" ]; then
        pass "adapter host QML: $adapter_host/$name"
    else
        fail "adapter host QML missing: $adapter_host/$name (fresh-root V0.8/V0.9 image prerequisite, docs/30 §1)"
    fi
done
if [ -x "$CLI" ]; then
    pass "CLI present: $CLI"
else
    fail "CLI missing or not executable: $CLI"
fi

# --- manager health --------------------------------------------------------
health=$(http_get "$MGR/health") || health=""
if [ -z "$health" ]; then
    fail "manager health unreachable at $MGR/health (need curl/wget/python3 on this side)"
else
    case "$health" in
        *'"ok":true'*) pass "manager health: $health" ;;
        *) fail "manager health is not ok: $health" ;;
    esac
fi

version=$(http_get "$MGR/") || version=""
if printf '%s' "$version" | grep -q 'SCOURGE package manager' 2>/dev/null; then
    pass "manager index responds"
else
    warn "manager index did not return the expected banner"
fi

layout_rev=$(http_get "$MGR/layout/rev") || layout_rev=""
if [ -n "$layout_rev" ]; then
    pass "layout revision: $layout_rev"
else
    fail "layout revision unreachable at $MGR/layout/rev"
fi

# --- package CLI / installed state ----------------------------------------
count=0
list_json=$("$CLI" list --json 2>/dev/null) || list_json=""
if [ -z "$list_json" ]; then
    fail "scourge-pkg list --json failed"
else
    count=$(printf '%s' "$list_json" | grep -c '"id"' 2>/dev/null | tr -d ' ')
    case "$list_json" in
        \[*) pass "scourge-pkg list --json: ${count:-0} package record(s)" ;;
        *) fail "scourge-pkg list --json did not return an array" ;;
    esac
fi

# Installed receipts are the second signal: the manager writes one record per
# installed package under state/installed. An unreadable or empty CLI list must
# not be mistaken for "nothing installed" when the UI artifacts below are
# missing. state/receipts is transaction history and is deliberately ignored.
case "${count:-0}" in
    ''|*[!0-9]*) installed=0 ;;
    *) installed=$count ;;
esac
if [ "$installed" -eq 0 ] && [ -d "$RW/scourge/state/installed" ]; then
    for record in "$RW/scourge/state/installed"/*.json; do
        [ -f "$record" ] || continue
        installed=$((installed + 1))
    done
fi

# --- OEM layout capture ----------------------------------------------------
oem="$RW/scourge/ui/oem_layout.json"
if [ ! -f "$oem" ] || [ ! -s "$oem" ]; then
    fail "oem_layout.json missing, empty or unreadable: $oem (capture it before car day)"
else
    pass "oem_layout.json: sha256/$(hash_file "$oem")"
    if ! command -v python3 >/dev/null 2>&1; then
        pending "oem_layout.json schema validation: python3 is absent on this side; copy the capture off the car and run oem_layout.py --validate host-side"
    elif validator=$(find_oem_validator); then
        if oem_err=$(python3 "$validator" --validate "$oem" 2>&1 >/dev/null); then
            pass "oem_layout.json schema valid: $validator"
        else
            fail "oem_layout.json invalid: $(printf '%s' "$oem_err" | tr '\012\015' '  ')"
        fi
    else
        fail "oem_layout.json not schema-validated: oem_layout.py not found or unreadable (set SCOURGE_OEM_VALIDATOR or install it at $TARGET/scripts/oem_layout.py)"
    fi
fi

# --- adapter and registry hashes ------------------------------------------
ui="$RW/scourge/ui"
for name in layout.json registry.json; do
    file="$ui/$name"
    if [ -f "$file" ] && [ -s "$file" ]; then
        pass "sha256/$name: $(hash_file "$file")"
    elif [ "$installed" -gt 0 ]; then
        fail "sha256/$name missing: $file ($installed package record(s) installed; the manager publishes it on apply)"
    else
        warn "sha256/$name not yet published: $file (no packages installed)"
    fi
done

registry="$ui/registry"
found=0
if [ -d "$registry" ]; then
    for file in "$registry"/*.json; do
        [ -f "$file" ] || continue
        found=$((found + 1))
        pass "registry $(basename "$file"): sha256/$(hash_file "$file")"
    done
fi
if [ "$found" -eq 0 ]; then
    warn "no published contribution registry yet: $registry"
fi

# --- update processes ------------------------------------------------------
for name in AppUpgrade AppScomoDM; do
    if proc_running "$name"; then
        fail "$name is running; no package mutation on car day"
    else
        pass "$name is not running"
    fi
done

# --- parked gate -----------------------------------------------------------
vehicle=$(http_get "$MGR/vehicle") || vehicle=""
if [ -z "$vehicle" ]; then
    fail "vehicle state unreachable at $MGR/vehicle"
else
    case "$vehicle" in
        *'"parked":true'*) pass "vehicle parked: $vehicle" ;;
        *) fail "vehicle is not parked/known: $vehicle" ;;
    esac
fi

# --- free space and inodes -------------------------------------------------
for path in / "$RW" /app; do
    if [ ! -d "$path" ]; then
        fail "filesystem path missing: $path"
        continue
    fi
    kb=$(free_kb "$path")
    inodes=$(free_inodes "$path")
    case "$kb" in
        ''|*[!0-9]*) fail "cannot read free bytes for $path" ;;
        *)
            if [ "$kb" -ge $((MIN_FREE_MB * 1024)) ]; then
                pass "$path free: $((kb / 1024)) MiB"
            else
                fail "$path free: $((kb / 1024)) MiB, need ${MIN_FREE_MB} MiB"
            fi
            ;;
    esac
    case "$inodes" in
        ''|*[!0-9]*) fail "cannot read free inodes for $path" ;;
        0) warn "$path reports no inode accounting (not an inode-limited filesystem)" ;;
        *)
            if [ "$inodes" -ge "$MIN_FREE_INODES" ]; then
                pass "$path free inodes: $inodes"
            else
                fail "$path free inodes: $inodes, need $MIN_FREE_INODES"
            fi
            ;;
    esac
done

# --- /rw_data backups ------------------------------------------------------
backups="$RW/scourge/backups"
if [ -d "$backups" ] && [ -n "$(ls -A "$backups" 2>/dev/null)" ]; then
    pass "manager backups present: $backups"
elif [ -e "$RW/backup/latest" ]; then
    pass "legacy backup chain present: $RW/backup/latest"
else
    warn "no manager backups under $backups and no $RW/backup/latest; reflash is the only rollback"
fi

# --- boot id ---------------------------------------------------------------
if [ -r /proc/sys/kernel/random/boot_id ]; then
    pass "boot id: $(cat /proc/sys/kernel/random/boot_id)"
else
    fail "cannot read /proc/sys/kernel/random/boot_id"
fi

printf 'SUMMARY: %d fail, %d warn, %d pending\n' "$FAILS" "$WARNS" "$PENDING"
[ "$FAILS" -eq 0 ] || exit 1
