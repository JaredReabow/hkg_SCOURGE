#!/bin/bash
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only

# Mode C adapter-package probe.
#
# WIP - harness scaffold, not VM-validated. The adapter host is the first-party
# Qt host from P5.1b/P5.5, installed in the image at
# /opt/scourge-adapter/run-adapter-host.sh or supplied read-only on the host
# share (SCOURGE_ADAPTER_HOST). It must drive the adapter QML against the
# staged manager registry and print exactly one line per contract check:
#
#   ADAPTER_CHECK adapter-registry PASS
#   ADAPTER_CHECK adapter-tile PASS
#   ADAPTER_CHECK adapter-page PASS
#   ADAPTER_CHECK adapter-input PASS
#   ADAPTER_CHECK adapter-1280 PASS
#   ADAPTER_CHECK adapter-1920 PASS
#
# This probe forwards each line to the serial log as it appears (so the
# scenario's screenshot checkpoints fire while the state is on screen), starts
# Weston for a visible frame, and turns a missing verdict into FAIL. Without a
# host it prints HARNESS_BLOCKED and exits 77: the scenario is BLOCKED, never a
# claimed pass. The probe copies no QML and reads no OEM bytes; the registry and
# package QML it points at are staged by the image build (P5.1b).
set -u
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/app/bin

SHARE=/media/host
OUT=/tmp/adapter-package
CHECKS="adapter-registry adapter-tile adapter-page adapter-input adapter-1280 adapter-1920"
HOST_SCRIPT=${SCOURGE_ADAPTER_HOST:-/opt/scourge-adapter/run-adapter-host.sh}
REGISTRY_ROOT=${SCOURGE_ADAPTER_REGISTRY:-/}

mkdir -p "$OUT"

[ -d "$SHARE" ] || { echo 'HARNESS_BLOCKED adapter-share-missing'; exit 77; }
if [ ! -x "$HOST_SCRIPT" ]; then
    HOST_SCRIPT=$SHARE/scourge-adapter/run-adapter-host.sh
fi
[ -x "$HOST_SCRIPT" ] || {
    echo "HARNESS_BLOCKED adapter-host-missing path=$HOST_SCRIPT (P5.1b image or share)"
    exit 77
}

echo "P31_NOTE adapter-host=$HOST_SCRIPT registry_root=$REGISTRY_ROOT"

# Weston provides the visible frame the scenario declares. The vendor userland
# has no session manager, so start it by hand exactly like ui-smoke.
export XDG_RUNTIME_DIR=/var/run/user/root
export LD_LIBRARY_PATH=/app/lib:/usr/lib
mkdir -p /rw_data/var/run/user/root /rw_data/var/log /rw_data/var/run/dbus
chmod 700 /rw_data/var/run/user/root
cp /etc/passwd.legacy /tmp/passwd 2>/dev/null || true
ln -sf /etc/shadow.Global /tmp/shadow 2>/dev/null || true
printf '[core]\nshell=fullscreen-shell.so\n' >/tmp/weston-adapter.ini
/usr/bin/weston --backend=drm-backend.so --use-pixman --tty=1 \
    --config=/tmp/weston-adapter.ini --socket=wayland-0 --idle-time=0 \
    </dev/tty1 >/tmp/weston-adapter.log 2>&1 &
sleep 6
if ! pidof weston >/dev/null 2>&1; then
    echo 'HARNESS_FAIL adapter-visible-frame (weston did not start)'
    tail -40 /tmp/weston-adapter.log 2>&1
    exit 1
fi
export WAYLAND_DISPLAY=wayland-0

# Stream the host's verdicts so checkpoints can capture the matching frame.
rm -f "$OUT/host.fifo"
mkfifo "$OUT/host.fifo"
(
    QT_QPA_PLATFORM=wayland \
    QT_QUICK_BACKEND=software \
    QML_XHR_ALLOW_FILE_READ=1 \
    SCOURGE_ADAPTER_REGISTRY="$REGISTRY_ROOT" \
    SCOURGE_ADAPTER_OUT="$OUT" \
    "$HOST_SCRIPT" >"$OUT/host.fifo" 2>&1
) &
HOST_PID=$!

: >"$OUT/adapter-host.log"
while IFS= read -r line; do
    line=${line%$'\r'}
    printf '%s\n' "$line" >>"$OUT/adapter-host.log"
    case "$line" in
        'ADAPTER_CHECK '*)
            rest=${line#ADAPTER_CHECK }
            name=${rest%% *}
            state=${rest##* }
            if [ "$state" = PASS ] || [ "$state" = FAIL ]; then
                echo "HARNESS_CHECK $name $state"
            else
                echo "HARNESS_FAIL $name (host state $state)"
            fi
            ;;
        *)
            printf '%s\n' "$line"
            ;;
    esac
done <"$OUT/host.fifo"
rm -f "$OUT/host.fifo"
wait "$HOST_PID"
HOST_RC=$?
echo "P31_NOTE adapter-host-rc=$HOST_RC"

STATUS=0
[ "$HOST_RC" -eq 0 ] || STATUS=1
for check in $CHECKS; do
    if grep -q "^ADAPTER_CHECK $check PASS$" "$OUT/adapter-host.log"; then
        : # forwarded live above so the screenshot checkpoint fires in time
    elif grep -q "^ADAPTER_CHECK $check FAIL$" "$OUT/adapter-host.log"; then
        STATUS=1
    else
        echo "HARNESS_FAIL $check (host emitted no verdict)"
        STATUS=1
    fi
done

if [ "$STATUS" -ne 0 ]; then
    echo 'ADAPTER_PACKAGE_RUN_FAIL'
    exit 1
fi
echo 'ADAPTER_PACKAGE_RUN_OK'
