#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).

# Preparation for the Mode V lab fixture tweaks-debloat-plugins.
# Mounts the payload stick containing tweaks-debloat-test/rootfs and
# runner.sh, overlays the package/helper files into a disposable rootfs,
# snapshots the originals, enables tweaks-core and hands PID 1 to the real
# vendor systemd 225. No OEM content is in the repository.
set -eu
export PATH=/bin:/sbin:/usr/bin:/usr/sbin

fail() { echo "P28_PREP_FAIL $1"; exit 1; }

STICK=/media/debloat-payload
ROOTSRC="$STICK/tweaks-debloat-test/rootfs"
RUNNER="$STICK/tweaks-debloat-test/runner.sh"
ORIG=/opt/debloat-vm/orig
LIST=/opt/debloat-vm/orig-files

mkdir -p /rw_data/var /etc/tmpfiles.d /var/volatile/log /var/volatile/tmp \
         /var/log /var/cache /var/lib /var/spool /run/lock
for link in /rw_data/var/run /rw_data/var/lock; do
    if [ -d "$link" ] && [ ! -L "$link" ]; then rm -rf "$link" || fail "cleanup $link"; fi
done
ln -sfn /run /rw_data/var/run || fail run-link
ln -sfn /run/lock /rw_data/var/lock || fail lock-link
if [ ! -f /tmp/passwd ]; then cp /etc/passwd.legacy /tmp/passwd || fail passwd; fi
grep -q '^messagebus:' /tmp/passwd 2>/dev/null || \
    echo 'messagebus:x:998:998:messagebus:/run/dbus:/bin/false' >> /tmp/passwd
printf 'd /run/dbus 0755 - - -\n' > /etc/tmpfiles.d/zz-p28-dbus.conf || fail tmpfiles

mount -o remount,rw / 2>/tmp/dp-remount.err || { sed -n '1,3p' /tmp/dp-remount.err; fail rootfs-remount; }
modprobe ehci-pci 2>/dev/null || true
modprobe usb-storage 2>/dev/null || true
modprobe sd_mod 2>/dev/null || true
sleep 3
mkdir -p "$STICK"
FOUND=0
for attempt in 1 2 3 4 5 6 7 8 9 10; do
    for dev in /dev/sd?; do
        [ -b "$dev" ] || continue
        mount -o ro "$dev" "$STICK" 2>/dev/null || continue
        if [ -f "$STICK/tweaks-debloat-test/marker" ]; then FOUND=1; break; fi
        umount "$STICK" 2>/dev/null || true
    done
    [ "$FOUND" = 1 ] && break
    sleep 1
done
[ "$FOUND" = 1 ] || fail payload-stick-missing
[ -d "$ROOTSRC" ] || fail rootfs-tree-missing
[ -f "$RUNNER" ] || fail runner-missing

rm -rf /opt/debloat-vm
mkdir -p /opt/debloat-vm
cp -a "$ROOTSRC/." / || fail rootfs-overlay-copy
cp "$RUNNER" /opt/debloat-vm/runner.sh || fail runner-copy
chmod 0755 /opt/debloat-vm/runner.sh
chmod 0755 /app/share/scourge/packages/tweaks-core/bin/tweaks-core \
    /app/share/scourge/packages/tweaks-core/bin/wrandr \
    /app/share/scourge/packages/tweaks-debloat-*/bin/*.sh 2>/dev/null || true
mkdir -p /log_data /run /opt/debloat-vm /etc/systemd/system/multi-user.target.wants

# Snapshot exact pre-plugin originals (bytes, mode, xattrs) before systemd
# starts tweaks-core and its default-active debloat helpers.
mkdir -p "$ORIG"
: > "$LIST"
snapshot_file() {
    rel=$1
    [ -f "$rel" ] || return 0
    dst="$ORIG$rel"
    mkdir -p "${dst%/*}" || return 1
    cp -a "$rel" "$dst" || return 1
    stat -c '%a' "$rel" > "$dst.mode" || return 1
    getfattr --absolute-names --dump -m- "$rel" 2>/dev/null | tail -n +2 \
        > "$dst.xattr" || true
    printf '%s\n' "$rel" >> "$LIST" || return 1
}
for rel in \
    /app/bin/AppLauncher.sh \
    /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/QHMI_HomeScreenMain_Advanced.qml \
    /app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Screen_HomeScreen_Widget_Advanced.qml \
    /rw_data/ioniqapp/qml/QHMI_HomeScreenMain_Advanced.qml \
    /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm.qml \
    /rw_data/ioniqapp/qml/Screen_AppStandbyClock_Confirm_Profile.qml \
    /rw_data/dlt/dlt.conf \
    /etc/systemd/system/connman.service.d/60-foreign.conf \
    /app/plugins/CCSSportsWidget/CCSSportsWidget.pluginspec \
    /app/plugins/DriverTalkWidget/DriverTalkWidget.pluginspec \
    /app/plugins/PHEVVehicleOSDWidget/PHEVVehicleOSDWidget.pluginspec \
    /app/plugins/WorldCupWidget/WorldCupWidget.pluginspec \
    /app/plugins/OlympicsWidget/OlympicsWidget.pluginspec \
    /app/plugins/NModeAwWidget/NModeAwWidget.pluginspec \
    /lib/systemd/system-generators/systemd-dbus1-generator \
    /lib/systemd/system-generators/systemd-debug-generator \
    /lib/systemd/system-generators/systemd-gpt-auto-generator \
    /lib/systemd/system-generators/systemd-hibernate-resume-generator \
    /lib/systemd/system-generators/systemd-rc-local-generator \
    /lib/systemd/system-generators/systemd-system-update-generator; do
    snapshot_file "$rel" || fail "snapshot $rel"
done

# Enable the real tweaks-core unit and the fastboot-ui-ready gate unit; the
# gate itself is a package file staged by the bundle fixture.
ln -sfn ../tweaks-core.service \
    /etc/systemd/system/multi-user.target.wants/tweaks-core.service || fail enable-core
[ -f /etc/systemd/system/fastboot-ui-ready.service ] || fail gate-unit-missing
ln -sfn ../fastboot-ui-ready.service \
    /etc/systemd/system/multi-user.target.wants/fastboot-ui-ready.service || fail enable-gate

cat > /etc/systemd/system/tweaks-debloat-vm-runner.service <<'UNITEOF'
[Unit]
Description=Mode V Tweaks debloat plugin lab runner
After=tweaks-core.service
Wants=tweaks-core.service
[Service]
Type=oneshot
RemainAfterExit=yes
ExecStart=/bin/bash /opt/debloat-vm/runner.sh
TimeoutStartSec=180
[Install]
WantedBy=multi-user.target
UNITEOF
chmod 0644 /etc/systemd/system/tweaks-debloat-vm-runner.service
ln -sfn ../tweaks-debloat-vm-runner.service \
    /etc/systemd/system/multi-user.target.wants/tweaks-debloat-vm-runner.service \
    || fail enable-runner

umount "$STICK" || fail payload-unmount
sync
echo 'P28_PREP_OK'
