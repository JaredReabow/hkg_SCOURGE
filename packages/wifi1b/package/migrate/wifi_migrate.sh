#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Gen5W_L EU 260128
# Legacy Wifi1b -> wifi namespace migration driver (Wifi1b-only).
#
# Old WiFi present is a STOP: this driver refuses while old WiFi is present or
# active. The historical packages/migrate tool is quarantined as unsupported
# (docs/38 §3.1): do not build or run it; STOP and preserve state. It verifies
# the exact Wifi1b adoption inventory, snapshots
# managed files and owner data, stops Wifi1b, restores the pre-Wifi1b shared
# QML from the legacy transaction ledger, moves owner data, renames the account
# and unit, installs the adapter QML, rebuilds the legacy registry bridge and
# writes /rw_data/wifi/.scourge-wifi-package. Rollback restores Wifi1b only.
#
# Usage:
#   wifi_migrate.sh --dry-run --payload DIR
#   wifi_migrate.sh --approve --payload DIR
#   wifi_migrate.sh --rollback --approve [--payload DIR]
#
# Test-only options: --root DIR --systemctl CMD --no-restart. Real car runs
# must use the defaults and an explicit --approve.
set -u
umask 077

HERE=$(CDPATH= cd -- "$(dirname "$0")" && pwd)
ROOT="/"
PAYLOAD=""
INVENTORY=""
BACKUP_ROOT=""
REGISTRY_ROOT=""
SHARED_QML_BASE=""
SYSTEMCTL="${WIFI_MIGRATE_SYSTEMCTL:-systemctl}"
DRY_RUN=0
APPROVE=0
ROLLBACK=0
NO_RESTART=0
SKIP_RADIO=0
JOURNAL=""
JOURNAL_DIR=""
APPLY_STARTED=0
IN_ROLLBACK=0

usage() {
    sed -n '2,22p' "$0" | sed 's/^# \{0,1\}//'
}

while [ $# -gt 0 ]; do
    case "$1" in
        --root) ROOT=$2; shift 2 ;;
        --payload) PAYLOAD=$2; shift 2 ;;
        --inventory) INVENTORY=$2; shift 2 ;;
        --backup-root) BACKUP_ROOT=$2; shift 2 ;;
        --registry-root) REGISTRY_ROOT=$2; shift 2 ;;
        --shared-qml-base) SHARED_QML_BASE=$2; shift 2 ;;
        --systemctl) SYSTEMCTL=$2; shift 2 ;;
        --journal) JOURNAL=$2; shift 2 ;;
        --dry-run) DRY_RUN=1; shift ;;
        --approve) APPROVE=1; shift ;;
        --rollback) ROLLBACK=1; shift ;;
        --no-restart) NO_RESTART=1; shift ;;
        --skip-radio-check) SKIP_RADIO=1; shift ;;
        -h|--help) usage; exit 0 ;;
        *) echo "unknown option: $1" >&2; exit 2 ;;
    esac
done

[ -d "$ROOT" ] || { echo "root does not exist: $ROOT" >&2; exit 2; }
ROOT=$(CDPATH= cd -- "$ROOT" && pwd)
[ -n "$PAYLOAD" ] || PAYLOAD="$HERE/.."
[ -d "$PAYLOAD" ] || { echo "payload directory missing: $PAYLOAD" >&2; exit 2; }
PAYLOAD=$(CDPATH= cd -- "$PAYLOAD" && pwd)
[ -n "$INVENTORY" ] || INVENTORY="$PAYLOAD/inventory/wifi1b.inventory.tsv"
[ -n "$BACKUP_ROOT" ] || BACKUP_ROOT="$ROOT/rw_data/.scourge-wifi-migration"
[ -n "$REGISTRY_ROOT" ] || REGISTRY_ROOT="$ROOT/rw_data/scourge/ui"

p() {
    case "$ROOT" in
        /) printf '/%s' "${1#/}" ;;
        *) printf '%s/%s' "${ROOT%/}" "${1#/}" ;;
    esac
}

RW_OLD=$(p /rw_data/wifi1b)
RW_NEW=$(p /rw_data/wifi)
RUN_OLD=$(p /run/wifi1b)
QML_ROOT=$(p /app/share/AppHomeScreen)
QML_DIR=$(p /app/share/AppHomeScreen/qml_eco3.0)
UNIT_OLD=$(p /etc/systemd/system/wifi1b-daemon.service)
UNIT_NEW=$(p /etc/systemd/system/wifi-daemon.service)
MDNS_OLD=$(p /etc/systemd/system/carplay_mdnsd.service.d/60-wifi1b-foreground.conf)
MDNS_NEW=$(p /etc/systemd/system/carplay_mdnsd.service.d/60-wifi-foreground.conf)
CONNMAN_DROPIN=$(p /etc/systemd/system/connman.service.d/60-scourge-nodevice.conf)
MARKER=$(p /rw_data/wifi/.scourge-wifi-package)
PASSWD_FILES="/etc/passwd /etc/passwd.legacy /etc/passwd.secure"
SHADOW_FILES="/etc/shadow /etc/shadow.Global"
SHARED_QML="HomeScreen/QHMI_HomeScreenMain_Advanced.qml
HomeScreen/QHMI_HomeScreenMain_Wide.qml
HomeScreen/Screen_HomeScreen_AllMenus.qml
HomeScreen/Screen_HomeScreen_Submenu_Setup.qml
component/QCustomizedMenuListAllowEmpty.qml"
LEGACY_QML="HomeScreen/Wifi1bPage.qml
component/Wifi1bTile.qml
component/Wifi1bSwitch.qml
component/Wifi1bButton.qml"

RESULT=""
LOG=""
say() { printf '%s\n' "$*" >> "${LOG:-/dev/null}" 2>/dev/null || true; }
emit() { printf '%s\n' "$*"; }
block() {
    emit "WIFI_MIGRATE"
    emit "status=BLOCKED"
    emit "reason=$1"
    shift
    for line in "$@"; do emit "$line"; done
    exit 2
}
fail() {
    emit "WIFI_MIGRATE"
    emit "status=FAIL"
    emit "reason=$1"
    shift
    for line in "$@"; do emit "$line"; done
    exit 2
}

on_exit() {
    rc=$?
    trap - EXIT INT TERM
    if [ "$APPLY_STARTED" = 1 ] && [ "$IN_ROLLBACK" != 1 ] && [ "$rc" -ne 0 ]; then
        IN_ROLLBACK=1
        printf 'WIFI_MIGRATE\nstatus=ROLLING_BACK\njournal=%s\n' "$JOURNAL_DIR" >&2
        sh "$0" --rollback --approve --root "$ROOT" --payload "$PAYLOAD" \
            --inventory "$INVENTORY" --backup-root "$BACKUP_ROOT" \
            --registry-root "$REGISTRY_ROOT" --systemctl "$SYSTEMCTL" \
            --journal "$JOURNAL_DIR" --no-restart >&2 || true
    fi
    exit "$rc"
}
trap on_exit EXIT INT TERM

sha256_of() {
    if command -v sha256sum >/dev/null 2>&1; then
        sha256sum "$1" 2>/dev/null | cut -d' ' -f1
    elif command -v sha256sum.coreutils >/dev/null 2>&1; then
        sha256sum.coreutils "$1" 2>/dev/null | cut -d' ' -f1
    else
        return 1
    fi
}
mode_of() { stat -c %a "$1" 2>/dev/null || true; }
is_symlink() { [ -L "$1" ]; }
account_line() { # file prefix
    [ -f "$1" ] || return 1
    grep -q "^$2:" "$1" 2>/dev/null
}
has_old_wifi() {
    [ -e "$UNIT_NEW" ] && return 0
    [ -e "$QML_DIR/HomeScreen/WifiPage.qml" ] && return 0
    [ -e "$QML_DIR/component/WifiTile.qml" ] && return 0
    for rel in $SHARED_QML; do
        grep -q 'WIFI_PAYLOAD_260128' "$QML_DIR/$rel" 2>/dev/null && return 0
    done
    return 1
}
systemctl_available() { command -v "$SYSTEMCTL" >/dev/null 2>&1; }
sc() { systemctl_available && "$SYSTEMCTL" "$@" 2>/dev/null; }

# ---- marker / rollback ----------------------------------------------------
if [ "$ROLLBACK" = 1 ]; then
    [ -n "$JOURNAL" ] || JOURNAL="$BACKUP_ROOT/latest"
    [ -d "$JOURNAL" ] || block "rollback-journal-missing" "journal=$JOURNAL"
    [ -f "$JOURNAL/state" ] || block "rollback-journal-incomplete" "journal=$JOURNAL"
    [ "$APPROVE" = 1 ] || block "approval-required" "rollback=1"
    . "$JOURNAL/state"
    [ -n "${SNAP_DATA:-}" ] && [ -d "$SNAP_DATA" ] || block "rollback-snapshot-missing"
    LOG="$JOURNAL/rollback.log"
    say "rollback start $(date -u 2>/dev/null || true)"
    if systemctl_available; then
        sc stop wifi-daemon.service || true
        sc disable wifi-daemon.service || true
    fi
    rm -f "$UNIT_NEW" "$MDNS_NEW" 2>/dev/null || true
    rm -f "$QML_DIR/HomeScreen/scourge-packages/wifi/Page.qml" \
          "$QML_DIR/component/scourge-packages/wifi/Tile.qml" \
          "$QML_DIR/component/scourge-packages/wifi/WifiSwitch.qml" \
          "$QML_DIR/component/scourge-packages/wifi/WifiButton.qml" \
          "$QML_DIR/component/scourge-packages/wifi/assets/wifi_icon_n.png" \
          "$QML_DIR/component/scourge-packages/wifi/assets/wifi_icon_d.png" 2>/dev/null || true
    rmdir "$QML_DIR/HomeScreen/scourge-packages/wifi" \
          "$QML_DIR/component/scourge-packages/wifi/assets" \
          "$QML_DIR/component/scourge-packages/wifi" 2>/dev/null || true
    # Legacy unit/drop-ins/QML from the snapshot. -p keeps the captured mode:
    # the snapshot ran under umask 077, so a plain cp would leave 0600 files
    # that the inventory mode gate refuses on reapply.
    [ -f "$SNAP_UNIT" ] && { cp -p "$SNAP_UNIT" "$UNIT_OLD" 2>/dev/null || fail "rollback-unit"; }
    [ -f "$SNAP_MDNS" ] && { mkdir -p "$(dirname "$MDNS_OLD")"; cp -p "$SNAP_MDNS" "$MDNS_OLD" 2>/dev/null || fail "rollback-mdns"; }
    [ -f "$SNAP_CONNMAN" ] && { mkdir -p "$(dirname "$CONNMAN_DROPIN")"; cp -p "$SNAP_CONNMAN" "$CONNMAN_DROPIN" 2>/dev/null || fail "rollback-connman"; }
    for rel in $LEGACY_QML; do
        [ -f "$JOURNAL/qml/$rel" ] && { mkdir -p "$(dirname "$QML_DIR/$rel")"; cp -p "$JOURNAL/qml/$rel" "$QML_DIR/$rel" 2>/dev/null || fail "rollback-qml"; }
    done
    for rel in $SHARED_QML; do
        [ -f "$JOURNAL/qml/$rel" ] && { cp -p "$JOURNAL/qml/$rel" "$QML_DIR/$rel" 2>/dev/null || fail "rollback-shared-qml"; }
    done
    # Generated Wifi1b icon assets (inventory `generated` rows).
    if [ -d "$JOURNAL/qml-assets" ]; then
        rm -rf "$QML_ROOT/wifi1b" 2>/dev/null || fail "rollback-qml-assets-remove"
        cp -a "$JOURNAL/qml-assets" "$QML_ROOT/wifi1b" 2>/dev/null || fail "rollback-qml-assets"
    fi
    # Account files from the snapshot.
    for name in passwd passwd.legacy passwd.secure shadow shadow.Global; do
        [ -f "$JOURNAL/accounts/$name" ] && { cp -p "$JOURNAL/accounts/$name" "$(p /etc/$name)" 2>/dev/null || fail "rollback-account-$name"; }
    done
    # Data back to Wifi1b; old WiFi is never restored.
    [ -d "$RW_NEW" ] && { rm -rf "$RW_NEW" 2>/dev/null || fail "rollback-rw-remove"; }
    [ -d "$RW_OLD" ] && { rm -rf "$RW_OLD" 2>/dev/null || fail "rollback-old-remove"; }
    cp -a "$SNAP_DATA" "$RW_OLD" 2>/dev/null || fail "rollback-data"
    rm -rf "$REGISTRY_ROOT/scourge-packages/wifi" 2>/dev/null || true
    rm -rf "$(p /app/share/scourge/packages/wifi)" 2>/dev/null || true
    if [ -f "$JOURNAL/registry.json" ]; then
        cp -f "$JOURNAL/registry.json" "$REGISTRY_ROOT/registry.json" 2>/dev/null || true
    else
        rm -f "$REGISTRY_ROOT/registry.json" 2>/dev/null || true
    fi
    [ -f "$JOURNAL/connman" ] || rm -f "$CONNMAN_DROPIN" 2>/dev/null || true
    [ -f "$JOURNAL/mdns" ] || rm -f "$MDNS_NEW" 2>/dev/null || true
    rm -f "$MARKER" 2>/dev/null || true
    if systemctl_available; then
        sc daemon-reload || true
        case "${PRIOR_ENABLED:-}" in enabled) sc enable wifi1b-daemon.service || true ;; esac
        case "${PRIOR_ACTIVE:-}" in active) sc start wifi1b-daemon.service || true ;; esac
    fi
    emit "WIFI_MIGRATE"
    emit "status=ROLLED_BACK"
    emit "restored=wifi1b"
    emit "old_wifi_restored=0"
    exit 0
fi

if [ -e "$MARKER" ]; then
    emit "WIFI_MIGRATE"
    emit "status=ALREADY_MIGRATED"
    emit "marker=$MARKER"
    emit "note=rollback restores Wifi1b only"
    exit 0
fi

# ---- preconditions --------------------------------------------------------
if has_old_wifi; then
    if systemctl_available; then
        active=$(sc is-active wifi-daemon.service || true)
        enabled=$(sc is-enabled wifi-daemon.service || true)
        case "$active" in active|activating)
            block "old-wifi-active" "unit=wifi-daemon.service" \
                  "action=STOP: old WiFi present; packages/migrate is quarantined (docs/38 §3.1); preserve state; no supported removal path" ;;
        esac
        case "$enabled" in enabled|enabled-runtime)
            block "old-wifi-enabled" "unit=wifi-daemon.service" \
                  "action=STOP: old WiFi present; packages/migrate is quarantined (docs/38 §3.1); preserve state; no supported removal path" ;;
        esac
    fi
    block "old-wifi-present" "path=/rw_data/wifi or wifi-daemon.service or WifiPage/WifiTile" \
          "action=STOP: old WiFi present; packages/migrate is quarantined (docs/38 §3.1); preserve state; no supported removal path"
fi
if [ -e "$RW_NEW" ]; then
    block "rw_data_wifi_collision" "path=/rw_data/wifi" \
          "action=stop; inspect/remove the unknown state before retrying"
fi

wifi1b_present=0
[ -d "$RW_OLD" ] && wifi1b_present=1
[ -e "$UNIT_OLD" ] && wifi1b_present=1
for f in $PASSWD_FILES $SHADOW_FILES; do
    account_line "$(p "$f")" wifi1b && wifi1b_present=1
done
if [ "$wifi1b_present" = 0 ]; then
    emit "WIFI_MIGRATE"
    emit "status=FRESH"
    emit "reason=no-wifi1b-install"
    emit "action=install wifi directly; no namespace rename"
    exit 0
fi
[ -d "$RW_OLD" ] || block "wifi1b-data-missing" "path=/rw_data/wifi1b"
[ -e "$UNIT_OLD" ] || block "wifi1b-unit-missing" "path=$UNIT_OLD"
account_line "$(p /etc/passwd)" wifi1b || block "wifi1b-account-missing" "file=/etc/passwd"
account_line "$(p /etc/shadow)" wifi1b || block "wifi1b-shadow-missing" "file=/etc/shadow"
[ -e "$UNIT_NEW" ] && block "wifi-unit-collision" "path=/etc/systemd/system/wifi-daemon.service"
for f in $PASSWD_FILES $SHADOW_FILES; do
    account_line "$(p "$f")" wifi && block "wifi-account-collision" "file=$f"
done
[ -f "$INVENTORY" ] || block "inventory-missing" "path=$INVENTORY"

# Verify every managed/generated/account entry before any write.
while IFS="	" read -r kind path spec mode note; do
    case "$kind" in
        ""|\#*) continue ;;
        managed)
            file=$(p "$path")
            [ -e "$file" ] || block "inventory-missing-file" "path=$path"
            is_symlink "$file" && block "inventory-symlink" "path=$path"
            [ -f "$file" ] || block "inventory-not-regular" "path=$path"
            case "$spec" in *__*|*@*) block "inventory-unresolved" "path=$path" ;; esac
            actual=$(sha256_of "$file") || block "sha256-unavailable" "path=$path"
            match=0
            for hash in $(printf '%s' "$spec" | tr ',' ' '); do
                [ "$actual" = "$hash" ] && match=1
            done
            [ "$match" = 1 ] || block "inventory-mismatch" "path=$path" "expected=$spec" "actual=$actual"
            actual_mode=$(mode_of "$file")
            [ -z "$mode" ] || [ "$actual_mode" = "$mode" ] || \
                block "inventory-mode-mismatch" "path=$path" "expected=$mode" "actual=$actual_mode"
            ;;
        generated)
            file=$(p "$path")
            [ -f "$file" ] && [ ! -L "$file" ] || block "generated-missing" "path=$path"
            ;;
        account)
            file=$(p "$path")
            if [ -f "$file" ]; then
                grep -Fqx "$spec" "$file" 2>/dev/null || \
                    block "account-mismatch" "path=$path" "expected=$spec"
            else
                case "$path" in
                    /etc/passwd|/etc/shadow) block "account-file-missing" "path=$path" ;;
                esac
            fi
            ;;
        owner) : ;;
        *) block "inventory-kind-unknown" "kind=$kind" ;;
    esac
done < "$INVENTORY"

# Unknown Wifi1b-managed QML/unit extras are a stop, not owner data.
for candidate in "$QML_DIR"/HomeScreen/Wifi1b* "$QML_DIR"/component/Wifi1b*; do
    [ -e "$candidate" ] || continue
    rel=${candidate#"$QML_DIR"/}
    known=0
    for known_rel in $LEGACY_QML; do [ "$rel" = "$known_rel" ] && known=1; done
    [ "$known" = 1 ] || block "unknown-managed-qml" "path=$rel"
done
for candidate in "$ROOT"/etc/systemd/system/wifi1b-*.service; do
    [ -e "$candidate" ] || continue
    [ "$candidate" = "$UNIT_OLD" ] || block "unknown-managed-unit" "path=${candidate#"$ROOT"}"
done

# Shared QML base: the Wifi1b ledger's original bytes, or an explicit base.
QML_ITEM_DIR="$RW_OLD/backup/latest/transaction"
QML_LEDGER="$QML_ITEM_DIR/files"
if [ -n "$SHARED_QML_BASE" ]; then
    [ -d "$SHARED_QML_BASE" ] || block "qml-base-missing" "path=$SHARED_QML_BASE"
    for rel in $SHARED_QML; do
        [ -f "$SHARED_QML_BASE/$rel" ] || block "qml-base-missing" "path=$SHARED_QML_BASE/$rel"
        grep -q 'WIFI1B_PAYLOAD\|Wifi1b' "$SHARED_QML_BASE/$rel" 2>/dev/null && \
            block "qml-base-dirty" "path=$SHARED_QML_BASE/$rel"
    done
else
    [ -f "$QML_LEDGER" ] || block "qml-ledger-missing" "path=$QML_LEDGER" \
        "action=use the rebased Wifi1b backup or pass --shared-qml-base"
    for rel in $SHARED_QML; do
        dest="/app/share/AppHomeScreen/qml_eco3.0/$rel"
        entry=$(grep -F "|$QML_DIR/$rel" "$QML_LEDGER" 2>/dev/null | head -n 1 || true)
        [ -n "$entry" ] || entry=$(grep -F "|$dest" "$QML_LEDGER" 2>/dev/null | head -n 1 || true)
        [ -n "$entry" ] || block "qml-ledger-missing-entry" "path=$dest"
        item=$(printf '%s' "$entry" | cut -d'|' -f1)
        existed=$(printf '%s' "$entry" | cut -d'|' -f2)
        [ "$existed" = 1 ] || block "qml-ledger-not-original" "path=$dest"
        [ -f "$QML_ITEM_DIR/$item" ] || block "qml-ledger-item-missing" "path=$dest"
        grep -q 'WIFI1B_PAYLOAD\|Wifi1b' "$QML_ITEM_DIR/$item" 2>/dev/null && \
            block "qml-ledger-dirty" "path=$dest"
    done
fi

# Old WiFi present is a STOP (packages/migrate is quarantined; docs/38 §3.1);
# the final service must not already own the names.
[ -e "$UNIT_NEW" ] && block "wifi-unit-collision" "path=$UNIT_NEW"
[ -e "$RW_NEW" ] && block "rw_data_wifi_collision" "path=$RW_NEW"

if [ "$DRY_RUN" = 1 ]; then
    emit "WIFI_MIGRATE"
    emit "status=OK"
    emit "mode=dry-run"
    emit "wifi1b_inventory=verified"
    emit "wifi1b_managed=verified"
    emit "old_wifi=absent"
    emit "plan=snapshot,quiesce,restore-shared-qml,data-move,account-rename,unit-replace,adapter-qml,registry,marker"
    emit "backup_root=$BACKUP_ROOT"
    exit 0
fi

[ "$APPROVE" = 1 ] || block "approval-required" "approval=required"
systemctl_available || block "systemctl-unavailable" "cmd=$SYSTEMCTL"

install_file() {
    src=$1
    dst=$2
    mode=${3:-644}
    [ -f "$src" ] || fail "payload-missing" "$src"
    mkdir -p "$(dirname "$dst")" 2>/dev/null || fail "mkdir" "$dst"
    cp -f "$src" "$dst" 2>/dev/null || fail "copy" "$src -> $dst"
    chmod "$mode" "$dst" 2>/dev/null || true
}

# ---- snapshot -------------------------------------------------------------
STAMP=$(date -u +%Y%m%dT%H%M%SZ 2>/dev/null || date +%s)
JOURNAL_DIR="$BACKUP_ROOT/$STAMP"
# One journal per migration: a reapply inside the same second must not reuse
# (and nest a copy into) the previous snapshot.
suffix=1
while [ -e "$JOURNAL_DIR" ]; do
    JOURNAL_DIR="$BACKUP_ROOT/$STAMP-$suffix"
    suffix=$((suffix + 1))
done
mkdir -p "$JOURNAL_DIR/data" "$JOURNAL_DIR/accounts" "$JOURNAL_DIR/qml" 2>/dev/null || fail "snapshot-mkdir"
LOG="$JOURNAL_DIR/migrate.log"
say "migration start $(date -u 2>/dev/null || true) root=$ROOT"
cp -a "$RW_OLD" "$JOURNAL_DIR/data/wifi1b" 2>/dev/null || fail "snapshot-data"
for f in $PASSWD_FILES $SHADOW_FILES; do
    name=$(basename "$f")
    [ -f "$(p "$f")" ] && cp -p "$(p "$f")" "$JOURNAL_DIR/accounts/$name" 2>/dev/null || true
done
[ -f "$UNIT_OLD" ] && cp -p "$UNIT_OLD" "$JOURNAL_DIR/unit" 2>/dev/null || true
[ -f "$MDNS_OLD" ] && cp -p "$MDNS_OLD" "$JOURNAL_DIR/mdns" 2>/dev/null || true
[ -f "$CONNMAN_DROPIN" ] && cp -p "$CONNMAN_DROPIN" "$JOURNAL_DIR/connman" 2>/dev/null || true
for rel in $LEGACY_QML $SHARED_QML; do
    [ -f "$QML_DIR/$rel" ] && { mkdir -p "$JOURNAL_DIR/qml/$(dirname "$rel")"; cp -p "$QML_DIR/$rel" "$JOURNAL_DIR/qml/$rel" 2>/dev/null || fail "snapshot-qml"; }
done
# Generated Wifi1b icon assets live outside the QML ledger; snapshot them so
# rollback and the reapply inventory gate see the pre-migration files.
[ -d "$QML_ROOT/wifi1b" ] && { cp -a "$QML_ROOT/wifi1b" "$JOURNAL_DIR/qml-assets" 2>/dev/null || fail "snapshot-qml-assets"; }
[ -f "$REGISTRY_ROOT/registry.json" ] && cp -p "$REGISTRY_ROOT/registry.json" "$JOURNAL_DIR/registry.json" 2>/dev/null || true

PRIOR_ENABLED=$(sc is-enabled wifi1b-daemon.service || true)
PRIOR_ACTIVE=$(sc is-active wifi1b-daemon.service || true)
SNAP_DATA="$JOURNAL_DIR/data/wifi1b"
SNAP_UNIT="$JOURNAL_DIR/unit"
SNAP_MDNS="$JOURNAL_DIR/mdns"
SNAP_CONNMAN="$JOURNAL_DIR/connman"
cat > "$JOURNAL_DIR/state" <<EOF
SNAP_DATA=$SNAP_DATA
SNAP_UNIT=$SNAP_UNIT
SNAP_MDNS=$SNAP_MDNS
SNAP_CONNMAN=$SNAP_CONNMAN
PRIOR_ENABLED=$PRIOR_ENABLED
PRIOR_ACTIVE=$PRIOR_ACTIVE
EOF
ln -sfn "$JOURNAL_DIR" "$BACKUP_ROOT/latest" 2>/dev/null || true
APPLY_STARTED=1

# ---- quiesce --------------------------------------------------------------
say "stop wifi1b-daemon.service (prior enabled=$PRIOR_ENABLED active=$PRIOR_ACTIVE)"
sc stop wifi1b-daemon.service || true
sc disable wifi1b-daemon.service || true
for proc in /proc/[0-9]*; do
    [ -r "$proc/exe" ] || continue
    exe=$(readlink "$proc/exe" 2>/dev/null || true)
    case "$exe" in
        "$RW_OLD/wifi1b_daemon"|"$RW_OLD/wifi1b_daemon (deleted)")
            kill -TERM "${proc#/proc/}" 2>/dev/null || true ;;
    esac
done
if [ "$SKIP_RADIO" != 1 ]; then
    status=$("$RW_OLD/wifi1b_daemon" --mode off 2>/dev/null || true)
    if ! printf '%s' "$status" | grep -q '"mode":"off"' || \
       ! printf '%s' "$status" | grep -q '"wlan_on":false'; then
        if [ -f "$RW_OLD/status.json" ] && \
           grep -q '"mode":"off"' "$RW_OLD/status.json" && \
           grep -q '"wlan_on":false' "$RW_OLD/status.json"; then
            :
        else
            fail "radio-not-off" "action=stop WiFi1b and verify both radios off, then retry"
        fi
    fi
fi

# ---- restore the pre-Wifi1b shared QML -----------------------------------
restore_shared_qml() {
    if [ -n "$SHARED_QML_BASE" ]; then
        for rel in $SHARED_QML; do
            mkdir -p "$(dirname "$QML_DIR/$rel")"
            cp -f "$SHARED_QML_BASE/$rel" "$QML_DIR/$rel" 2>/dev/null || return 1
        done
        return 0
    fi
    for rel in $SHARED_QML; do
        dest="/app/share/AppHomeScreen/qml_eco3.0/$rel"
        entry=$(grep -F "|$QML_DIR/$rel" "$QML_LEDGER" 2>/dev/null | head -n 1 || true)
        [ -n "$entry" ] || entry=$(grep -F "|$dest" "$QML_LEDGER" | head -n 1)
        item=$(printf '%s' "$entry" | cut -d'|' -f1)
        mkdir -p "$(dirname "$QML_DIR/$rel")"
        cp -f "$QML_ITEM_DIR/$item" "$QML_DIR/$rel" 2>/dev/null || return 1
    done
}
restore_shared_qml || fail "restore-shared-qml"
for rel in $SHARED_QML; do
    grep -q 'WIFI1B_PAYLOAD\|Wifi1b' "$QML_DIR/$rel" 2>/dev/null && \
        fail "shared-qml-dirty" "path=$rel"
done

# ---- data move + managed rename ------------------------------------------
mv "$RW_OLD" "$RW_NEW" 2>/dev/null || fail "data-move"
if [ -f "$RW_NEW/wifi1b_daemon" ]; then
    mv -f "$RW_NEW/wifi1b_daemon" "$RW_NEW/wifi_daemon" 2>/dev/null || fail "daemon-rename"
fi
rm -f "$RW_NEW/bin/wifi1b_qmlpatch" 2>/dev/null || true
rm -rf "$RUN_OLD" 2>/dev/null || true
rm -f "$RW_NEW/bin/opi-usb0-up.sh" 2>/dev/null || true

# Install the final package-owned payload. The package manager repeats this
# idempotently after the legacy handoff; the driver does it so a Wifi1b-only
# unit reaches the final steady state without a second apply.
install_file "$PAYLOAD/bin/wifi_daemon" "$RW_NEW/wifi_daemon" 755
install_file "$PAYLOAD/bin/dropbearmulti" "$RW_NEW/bin/dropbearmulti" 755
install_file "$PAYLOAD/config/ports.json" "$RW_NEW/ports.json" 644
[ -f "$PAYLOAD/wifi.txt.sample" ] && install_file "$PAYLOAD/wifi.txt.sample" "$RW_NEW/wifi.txt.sample" 644
install_file "$PAYLOAD/migrate/wifi_migrate.sh" "$(p /app/share/scourge/packages/wifi/migrate/wifi_migrate.sh)" 755
install_file "$PAYLOAD/inventory/wifi1b.inventory.tsv" "$(p /app/share/scourge/packages/wifi/inventory/wifi1b.inventory.tsv)" 644
install_file "$PAYLOAD/meta/package.env" "$(p /app/share/scourge/packages/wifi/package.env)" 644
[ -f "$PAYLOAD/README.txt" ] && install_file "$PAYLOAD/README.txt" "$(p /app/share/scourge/packages/wifi/README.txt)" 644

# ---- account rename ------------------------------------------------------
rename_account_file() {
    file=$1
    [ -f "$file" ] && [ ! -L "$file" ] || return 0
    tmp=$(mktemp "${file}.wifi.XXXXXX" 2>/dev/null) || return 1
    sed -e 's/^wifi1b:/wifi:/' \
        -e 's#/rw_data/wifi1b#/rw_data/wifi#g' \
        -e 's/^wifi:x:0:0:WiFi2:/wifi:x:0:0:WiFi:/' \
        "$file" > "$tmp" 2>/dev/null || { rm -f "$tmp"; return 1; }
    chmod "$(mode_of "$file")" "$tmp" 2>/dev/null || true
    mv -f "$tmp" "$file" 2>/dev/null || { rm -f "$tmp"; return 1; }
    return 0
}
for f in $PASSWD_FILES $SHADOW_FILES; do
    rename_account_file "$(p "$f")" || fail "account-rename" "file=$f"
done
account_line "$(p /etc/passwd)" wifi || fail "account-rename-readback" "file=/etc/passwd"
account_line "$(p /etc/shadow)" wifi || fail "account-rename-readback" "file=/etc/shadow"

# ---- unit + drop-ins -----------------------------------------------------
rm -f "$UNIT_OLD" 2>/dev/null || true
mkdir -p "$(dirname "$UNIT_NEW")"
cp -f "$PAYLOAD/systemd/wifi-daemon.service" "$UNIT_NEW" 2>/dev/null || fail "unit-install"
chmod 644 "$UNIT_NEW" 2>/dev/null || true
mkdir -p "$(dirname "$MDNS_NEW")" "$(dirname "$CONNMAN_DROPIN")"
cp -f "$PAYLOAD/systemd/60-wifi-foreground.conf" "$MDNS_NEW" 2>/dev/null || fail "mdns-install"
cp -f "$PAYLOAD/systemd/60-connman-nodevice.conf" "$CONNMAN_DROPIN" 2>/dev/null || fail "connman-install"
install_file "$PAYLOAD/systemd/60-wifi-foreground.conf" \
    "$(p /app/share/scourge/packages/wifi/systemd/60-wifi-foreground.conf)" 644
install_file "$PAYLOAD/systemd/60-connman-nodevice.conf" \
    "$(p /app/share/scourge/packages/wifi/systemd/60-connman-nodevice.conf)" 644
rm -f "$MDNS_OLD" 2>/dev/null || true
sc daemon-reload || true

# ---- adapter QML ---------------------------------------------------------
rm -f "$QML_DIR/HomeScreen/Wifi1bPage.qml" "$QML_DIR/component/Wifi1bTile.qml" \
      "$QML_DIR/component/Wifi1bSwitch.qml" "$QML_DIR/component/Wifi1bButton.qml" 2>/dev/null || true
rm -rf "$QML_ROOT/wifi1b" 2>/dev/null || true
mkdir -p "$QML_DIR/HomeScreen/scourge-packages/wifi" \
         "$QML_DIR/component/scourge-packages/wifi/assets"
cp -f "$PAYLOAD/qml/Page.qml" "$QML_DIR/HomeScreen/scourge-packages/wifi/Page.qml" 2>/dev/null || fail "adapter-page"
cp -f "$PAYLOAD/qml/Tile.qml" "$QML_DIR/component/scourge-packages/wifi/Tile.qml" 2>/dev/null || fail "adapter-tile"
cp -f "$PAYLOAD/qml/WifiSwitch.qml" "$QML_DIR/component/scourge-packages/wifi/WifiSwitch.qml" 2>/dev/null || fail "adapter-switch"
cp -f "$PAYLOAD/qml/WifiButton.qml" "$QML_DIR/component/scourge-packages/wifi/WifiButton.qml" 2>/dev/null || fail "adapter-button"
cp -f "$PAYLOAD/qml/assets/wifi_icon_n.png" "$PAYLOAD/qml/assets/wifi_icon_d.png" \
      "$QML_DIR/component/scourge-packages/wifi/assets/" 2>/dev/null || fail "adapter-assets"

# ---- registry bridge -----------------------------------------------------
GENERATION=$(sed -n 's/.*"generation"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' \
    "$PAYLOAD/config/ports.json" 2>/dev/null | head -n 1)
[ -n "$GENERATION" ] || GENERATION=1
mkdir -p "$REGISTRY_ROOT" 2>/dev/null || fail "registry-mkdir"
REV=1
if [ -f "$REGISTRY_ROOT/registry.json" ]; then
    OLD_REV=$(sed -n 's/.*"revision"[[:space:]]*:[[:space:]]*\([0-9][0-9]*\).*/\1/p' \
        "$REGISTRY_ROOT/registry.json" 2>/dev/null | head -n 1)
    [ -n "$OLD_REV" ] && REV=$((OLD_REV + 1))
fi
TMP_REG=$(mktemp "$REGISTRY_ROOT/.registry.XXXXXX" 2>/dev/null) || fail "registry-temp"
cat > "$TMP_REG" <<EOF
{
  "schema": 1,
  "revision": $REV,
  "source": "wifi-migrate",
  "manifests": [
    {
      "id": "wifi",
      "tile_id": "wifi",
      "title": "WiFi",
      "subtitle": "WiFi",
      "glyph": "W",
      "tile_qml": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/Tile.qml",
      "page_qml": "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/wifi/Page.qml",
      "icon": "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/wifi/assets/wifi_icon_n.png",
      "qml_generation": $GENERATION
    }
  ]
}
EOF
mv -f "$TMP_REG" "$REGISTRY_ROOT/registry.json" 2>/dev/null || fail "registry-write"

# ---- marker --------------------------------------------------------------
cat > "$MARKER" <<EOF
package=wifi
lineage=scourge.wifi
version=0.9.0
migrated_from=wifi1b
journal=$JOURNAL_DIR
EOF
chmod 644 "$MARKER" 2>/dev/null || true

# ---- service continuity + UI refresh ------------------------------------
case "$PRIOR_ENABLED" in
    enabled) sc enable wifi-daemon.service || say "warning: enable failed" ;;
esac
case "$PRIOR_ACTIVE" in
    active) sc start wifi-daemon.service || say "warning: start failed" ;;
esac
if [ "$NO_RESTART" != 1 ]; then
    rm -rf "$(p /root/.cache/qtshadercache)" "$(p /root/.cache/AppHomeScreen)" \
           "$(p /root/.cache/qmlcache)" "$(p /tmp/qmlcache)" 2>/dev/null || true
    if [ -n "${SCOURGE_HOME_RESTART:-}" ] && [ -x "$SCOURGE_HOME_RESTART" ]; then
        "$SCOURGE_HOME_RESTART" >> "$LOG" 2>&1 || say "warning: home restart failed"
    fi
fi

cat > "$JOURNAL_DIR/result.txt" <<EOF
status=OK
package=wifi
migrated_from=wifi1b
journal=$JOURNAL_DIR
registry_revision=$REV
EOF
APPLY_STARTED=0
say "migration complete"
emit "WIFI_MIGRATE"
emit "status=OK"
emit "mode=applied"
emit "package=wifi"
emit "migrated_from=wifi1b"
emit "journal=$JOURNAL_DIR"
emit "registry_revision=$REV"
emit "old_wifi_restored=0"
exit 0
