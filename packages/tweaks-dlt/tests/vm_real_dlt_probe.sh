#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# TARGET: Ioniq 5 Gen5W_L, firmware NE_E.EUR.S5W_L.001.001.260128 (EU).
#
# Mode C research-VM probe for tweaks-dlt against the real vendor dlt-daemon,
# dlt-system and dlt-control (not the fake tooling of tests/test_dlt.sh).
# Guest-side script; expected share layout at /media/host:
#   tweaks-core   static daemon built by packages/tweaks-core (make all)
#   http_client   tiny static HTTP client (GET/POST <path>, port 18096)
#   log.dlt       synthetic DLT storage record for footprint verification
# Run from the guest with (copy this script to the share as probe.sh):
#   sh /media/host/probe.sh
# Lab evidence only; not vendor `dlt.conf` policy validation and not car-validated.
set -eu
export PATH=/bin:/sbin:/usr/bin:/usr/sbin:/app/bin
export LD_LIBRARY_PATH=/usr/lib:/app/lib
D=/tmp/dlt-real-test
rm -rf "$D"
mkdir -p "$D/rw" /rw_data/dlt /tmp/dltrun /log_data/dltlog
cp /media/host/tweaks-core /media/host/http_client "$D/"
cp /media/host/log.dlt /log_data/dltlog/20261215_000001.dlt
chmod +x "$D/tweaks-core" "$D/http_client"

cat > /rw_data/dlt/dlt.conf <<'CONF'
ECUId = ECU1
LoggingLevel = 6
ContextLogLevel = 4
ControlSocketPath = /tmp/dlt-ctrl.sock
OfflineTraceDirectory = /log_data/dltlog
OfflineTraceFileSize = 1000000
OfflineTraceMaxSize = 5000000
CONF
cat > /rw_data/dlt/dlt-system.conf <<'CONF'
SyslogEnable = 0
JournalEnable = 0
FiletransferEnable = 0
LogFileEnable = 0
ShellEnable = 0
CONF
sha256sum /rw_data/dlt/dlt.conf > "$D/dltconf.before"

/bin/busybox ifconfig lo 127.0.0.1 up >/dev/null 2>&1 ||
    ifconfig lo 127.0.0.1 up >/dev/null 2>&1 || true
export DLT_PIPE_DIR=/tmp/dltrun
dlt-daemon -t /tmp/dltrun -c /rw_data/dlt/dlt.conf >/tmp/dlt-daemon.log 2>&1 &
DPID=$!
sleep 1
dlt-system -c /rw_data/dlt/dlt-system.conf >/tmp/dlt-system.log 2>&1 &
SPID=$!
trap 'kill ${TPID:-0} $SPID $DPID 2>/dev/null || true' EXIT
sleep 3
echo "== real loginfo =="
dlt-control -u -j localhost 2>&1 | head -30
dlt-control -u -j localhost 2>&1 | grep -q 'MGR' || {
    echo "NO_REAL_MGR_CONTEXT"
    cat /tmp/dlt-system.log
    exit 1
}

cat > "$D/rw/config.conf" <<CFG
config_version=3
cluster_fix=0
infotainment_fix=0
wrandr_path=$D/missing-wrandr
persist_helper=$D/missing-helper
dbus_send_path=$D/missing-dbus
dlt_control_path=/usr/bin/dlt-control
dlt_log_dir=/log_data/dltlog
CFG
"$D/tweaks-core" --rw-dir "$D/rw" --port 18096 --no-dbus >"$D/daemon.log" 2>&1 &
TPID=$!
i=0
while [ $i -lt 50 ]; do
    [ -f "$D/rw/status.json" ] && break
    i=$((i+1)); sleep 0.2
done
[ -f "$D/rw/status.json" ] || { echo NO_STATUS; cat "$D/daemon.log"; exit 1; }
"$D/http_client" GET /control/dlt.context > "$D/ctx.json" || {
    echo "GET_FAIL"
    cat "$D/ctx.json"
    exit 1
}
cat "$D/ctx.json"
grep -q '"ok":true' "$D/ctx.json"
grep -q '"value":"SYS:MGR"' "$D/ctx.json"
grep -q 'Context of main dlt system manager' "$D/ctx.json"
grep -q 'Log footprint:' "$D/ctx.json"
REV=$(sed -n 's/.*"state_revision":"\([0-9]*\)".*/\1/p' "$D/ctx.json" | head -1)
[ -n "$REV" ]
"$D/http_client" POST "/control/dlt.level?value=2&state_revision=$REV" > "$D/set.json" || {
    echo POST_FAIL
    cat "$D/set.json"
    exit 1
}
cat "$D/set.json"
grep -q '"status":"applied"' "$D/set.json"
grep -q '"value":2' "$D/set.json"
sleep 1
echo "== real loginfo after set =="
dlt-control -u -j localhost 2>&1 | head -30
dlt-control -u -j localhost 2>&1 | grep -Eq 'MGR[[:space:]]+2[[:space:]]' || {
    echo "REAL_LEVEL_NOT_SET"
    exit 1
}
"$D/http_client" GET /control/dlt.context > "$D/ctx2.json"
cat "$D/ctx2.json"
grep -q 'Level: Error (2)' "$D/ctx2.json"
grep -q 'Log footprint: 150 B in 3 messages (1 files sampled)' "$D/ctx2.json"
sha256sum -c "$D/dltconf.before" >/dev/null || { echo DLT_CONF_WRITTEN; exit 1; }
echo "VM_DLT_REAL_DAEMON_PASS"
