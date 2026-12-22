#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
#
# TARGET: AU Linux Gen5W 260319 head unit, run as root:  sh install-persist.sh [--yes]
# Run from the kit folder /rw_data/hudnav/bin (it expects hudnav-aa-boot.sh, hudnav-bootguard.sh,
# hudnav-storeguard.sh and the four .service files next to it). Without --yes: report only.
#
# Installs the persistent Android Auto -> HUD feature with its fallbacks:
#   1. settings-store guard: OPT-IN only (HUDNAV_STOREGUARD=1) until its /Data/mnt-wt mount-order
#      question is answered on the car; by default it is neither saved, armed nor installed
#   2. boot guard v3: arm it (two genuinely failed UI boots in a row -> automatic rollback = kit renamed)
#   3. four units into /etc/systemd/system + links in multi-user.target.wants (the ONLY change to /).
#      hudnav-premount.service bind-mounts the patched AA/CP copies BEFORE the
#      vendor services start, so the boot script never has to restart them.
#   4. nav gate /rw_data/hudnav/aa-nav-enable. The master switch /rw_data/hudnav/enabled (CAN
#      transmission) is NOT created here: install and transmit are separate steps.
# It does not start anything now. Reference-only (WIP): see ../README.md.
# Undo: uninstall-persist.sh --yes (or delete /rw_data/hudnav/enabled to disable without uninstalling).
#
# Test hooks: HUDNAV_ROOT (fake root; skips remount/systemctl), HUDNAV_PATH_PREPEND.
set -u
PATH="${HUDNAV_PATH_PREPEND:+$HUDNAV_PATH_PREPEND:}/bin:/sbin:/usr/bin:/usr/sbin"
R="${HUDNAV_ROOT:-}"
KIT="$R/rw_data/hudnav"
BIN="$KIT/bin"
SD="$R/etc/systemd/system"
WANTS="$SD/multi-user.target.wants"
BG="$R/rw_data/hudnav-bootguard"
SG="$R/rw_data/hudnav-storeguard"
UNITS="hudnav-bootguard.service hudnav-bootok.service hudnav-premount.service hudnav-aa.service"
YES=0; [ "${1:-}" = "--yes" ] && YES=1

fail() { echo "REFUSE: $*" >&2; exit 1; }

# ---- preflight (always, read-only) ----
[ ! -e "$R/etc/ld.so.preload" ] || fail "/etc/ld.so.preload exists"
for f in hudnav-aa-boot.sh hudnav-premount.sh hudnav-bootguard.sh hudnav-storeguard.sh aa-session.sh hudnav-run.sh hudnavd \
         micom-send micom-send-tp CANService AppProjection.aa aa_shim.so SHA256SUMS $UNITS; do
    [ -f "$BIN/$f" ] || fail "missing $BIN/$f"
done
(cd "$BIN" && sha256sum -c SHA256SUMS >/dev/null 2>&1) || fail "kit does not match $BIN/SHA256SUMS"
sh "$BIN/hudnav-storeguard.sh" status 2>/dev/null | grep -q 'live resource-table-cfg.itz: valid' || fail "settings index not healthy; not installing"
for u in $UNITS; do [ -e "$SD/$u" ] && fail "$SD/$u already exists (run uninstall-persist.sh first)"; done
echo "preflight OK: no preload, kit files match SHA256SUMS (the manifest may not cover the whole boot set), settings store healthy, units not yet installed"

if [ "$YES" != 1 ]; then
    echo "REPORT ONLY (add --yes): would arm the boot guard (the settings guard is opt-in),"
    echo "  install $UNITS into $SD (+ links in $WANTS), create $KIT/aa-nav-enable (NOT $KIT/enabled)"
    echo "  hudnav-premount.service runs before carplay_iAP2.service and ApplicationLauncher.service"
    exit 0
fi

# ---- 1. settings-store guard ----
# Disabled by default until the /Data/mnt-wt mount-order question in
# storeguard/README.md is answered on the car. Do not save/arm a guard that
# may write to the empty mountpoint; enable it explicitly after verification
# (HUDNAV_STOREGUARD=1; its unit hudnav-storeguard.service is then installed by hand).
if [ "${HUDNAV_STOREGUARD:-0}" = 1 ]; then
    mkdir -p "$SG" && cp "$BIN/hudnav-storeguard.sh" "$SG/hudnav-storeguard.sh" && chmod 755 "$SG/hudnav-storeguard.sh" || fail "storeguard copy"
    HUDNAV_ROOT="$R" sh "$SG/hudnav-storeguard.sh" save || fail "storeguard save failed"
    : > "$SG/armed"; echo "storeguard: good copy saved, armed (its unit is NOT installed; see storeguard/README.md step 3)"
else
    echo "storeguard: skipped (opt-in, see storeguard/README.md)"
fi

# ---- 2. boot guard ----
mkdir -p "$BG" && cp "$BIN/hudnav-bootguard.sh" "$BG/hudnav-bootguard.sh" && chmod 755 "$BG/hudnav-bootguard.sh" || fail "bootguard copy"
rm -f "$BG/pending" "$BG/rolled_back" "$BG/failed" "$BG/parked"; echo 0 > "$BG/fails"; : > "$BG/armed"; echo "bootguard: armed"

# ---- 3. units (the only change to /) ----
if [ -z "$R" ]; then mount -o remount,rw / || fail "remount rw failed"; fi
ok=1
for u in $UNITS; do
    cp "$BIN/$u" "$SD/$u" && chmod 644 "$SD/$u" && ln -sf "/etc/systemd/system/$u" "$WANTS/$u" || ok=0
done
sync
if [ -z "$R" ]; then mount -o remount,ro / || echo "WARNING: remount ro failed"; fi
[ "$ok" = 1 ] || fail "unit install incomplete (run uninstall-persist.sh --yes)"
if [ -z "$R" ]; then systemctl daemon-reload; fi
echo "units installed: $UNITS"

# ---- 4. switches ----
chmod 755 "$BIN/hudnav-aa-boot.sh" "$BIN/hudnav-premount.sh" "$BIN/aa-session.sh" "$BIN/hudnav-run.sh" "$BIN/hudnavd" \
          "$BIN/micom-send" "$BIN/micom-send-tp" "$BIN/CANService" "$BIN/AppProjection.aa"
rm -f "$KIT/premount.stamp"   # first boot after (re)install runs the full premount check
: > "$KIT/aa-nav-enable"; sync
echo "INSTALLED (units only). CAN transmission is still OFF."
echo "After the Phase-4 soak, enable it explicitly with: touch $KIT/enabled"
echo "Then reboot (car off/on); check $KIT/boot.log and $BG/log afterwards."
