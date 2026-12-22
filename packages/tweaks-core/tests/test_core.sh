#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Daemon smoke test (no hardware, no root required).
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(dirname "$HERE")
BIN="$ROOT/src/tweaks_core"
[ -x "$BIN" ] || make -C "$ROOT/src"
TMP=$(mktemp -d /tmp/tweaks-daemon-test.XXXXXX)
trap 'rm -rf "$TMP"' EXIT
mkdir -p "$TMP/rw"

cat > "$TMP/fake-wrandr" <<EOF
#!/bin/sh
echo "\$@" >> "$TMP/wrandr.log"
exit 0
EOF
chmod +x "$TMP/fake-wrandr"

cat > "$TMP/fake-dbus" <<EOF
#!/bin/sh
echo "\$*" >> "$TMP/dbus.log"
echo "method return"
exit 0
EOF
chmod +x "$TMP/fake-dbus"

cat > "$TMP/rw/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
warmth_override=6
force_filter_on=1
projection_always=1
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw/missing-helper
dbus_send_path=$TMP/fake-dbus
EOF

out=$("$BIN" --rw-dir "$TMP/rw" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["ok"] is True; assert d["cluster_fix"] == 1; assert d["infotainment_fix"] == 1; assert d["filter_active"] == 1; assert d["warmth_level"] == 6; assert d["gamma"] == "128:115:102"; assert d["projection_active"] == 1; assert d["main_applied"] == 1'

# The front display is tinted through the brightness channel on CRTC 1.
grep -q -- '--crtc=1 --brightness=128:115:102' "$TMP/wrandr.log"
test "$(cat "$TMP/rw/cluster_gamma")" = "128:115:102"

# Infotainment fix off must disarm the wrapper state and stop applying.
"$BIN" --rw-dir "$TMP/rw" --set infotainment_fix=0 >/dev/null
out=$("$BIN" --rw-dir "$TMP/rw" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["infotainment_fix"] == 0; assert d["main_applied"] == 0'
test "$(cat "$TMP/rw/cluster_gamma")" = "off"

# Manual projection state overrides the automatic source.
cat > "$TMP/rw/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
warmth_override=3
force_filter_on=1
projection_always=0
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw/missing-helper
dbus_send_path=$TMP/fake-dbus
EOF
echo 0 > "$TMP/rw/projection_state"
out=$("$BIN" --rw-dir "$TMP/rw" --status --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["projection_active"] == 0; assert d["projection_source"] == "manual"'
echo 1 > "$TMP/rw/projection_state"
out=$("$BIN" --rw-dir "$TMP/rw" --status --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["projection_active"] == 1'

# Night mode must stay on while projection is active even when the vendor
# flips the blue-light filter off (the CarPlay scenario): the cluster is
# re-asserted through the micom CAN blue-light signal and the front display
# keeps the last known warmth through wrandr --brightness.
cat > "$TMP/fake-persist-night" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=0"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:128:128"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:116:104"
    ;;
esac
EOF
chmod +x "$TMP/fake-persist-night"
cat > "$TMP/rw/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
poll_ms=1000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/fake-persist-night
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw/tzdata_version
offline_status_path=$TMP/offline-night
dbus_send_path=$TMP/fake-dbus
EOF
echo 2026f > "$TMP/rw/tzdata_version"
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
echo 1 > "$TMP/rw/projection_state"
out=$("$BIN" --rw-dir "$TMP/rw" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 0, d; assert d["night_forced"] == 1, d; assert d["blu_forced"] == 1, d; assert d["blu_status_sent"] == 2, d; assert d["blu_level_sent"] == 5, d; assert d["main_applied"] == 1, d'
# The cluster amber is re-asserted via micom CAN 0x063F (status bit 26, level bit 12).
grep -q -- '--system --print-reply --reply-timeout=8000 --dest=com.lge.car.micom /Can com.lge.car.micom.can.SetCANFixedMicomRecv array:byte:0x06,0x3f int32:26 int32:2 int32:2' "$TMP/dbus.log"
grep -q -- 'array:byte:0x06,0x3f int32:12 int32:4 int32:5' "$TMP/dbus.log"
# The front display keeps the vehicle brightness, not neutral.
grep -q -- '--crtc=1 --brightness=128:116:104' "$TMP/wrandr.log"
test "$(cat "$TMP/rw/cluster_gamma")" = "128:116:104"

# Projection off + filter off -> force ends, cluster restored to off,
# front display neutral, wrapper disarmed.
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
echo 0 > "$TMP/rw/projection_state"
out=$("$BIN" --rw-dir "$TMP/rw" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["night_forced"] == 0, d; assert d["blu_forced"] == 0, d; assert d["blu_status_sent"] == 1, d; assert d["main_applied"] == 0, d'
grep -q -- 'array:byte:0x06,0x3f int32:26 int32:2 int32:1' "$TMP/dbus.log"
test "$(cat "$TMP/rw/cluster_gamma")" = "off"

# HTTP server: /status, /set, /restore. Tweaks controls are intentionally
# usable while the vehicle is moving; no Park file is required here.
"$BIN" --rw-dir "$TMP/rw" --port 18091 --no-dbus >/dev/null 2>&1 &
pid=$!
trap 'kill $pid 2>/dev/null || true; rm -rf "$TMP"' EXIT
i=0
while [ $i -lt 30 ]; do
    if python3 - "$TMP/rw/status.json" <<'PY' 2>/dev/null
import json,sys
json.load(open(sys.argv[1]))
PY
    then break; fi
    i=$((i+1)); sleep 0.2
done
python3 - "$TMP/rw/config.conf" <<'PY'
import json,os,sys,urllib.request
cfg=sys.argv[1]
d=json.load(urllib.request.urlopen("http://127.0.0.1:18091/status", timeout=3))
assert d["ok"] is True and d["cluster_fix"] == 1
# docs/26 control API: stable id, current value, state revision.
d=json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))
assert d["ok"] is True and d["id"] == "night-mode.cluster" and d["value"] is True
rev0 = d["state_revision"]
req=urllib.request.Request("http://127.0.0.1:18091/control/night-mode.cluster?value=0&state_revision="+str(rev0), method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["status"] == "applied" and d["value"] is False and d["state_revision"] != rev0
rev_invalid = json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))["state_revision"]
try:
    urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:18091/control/night-mode.cluster?value=1", method="POST"), timeout=3)
except urllib.error.HTTPError as e:
    assert e.code == 400, e.code
else:
    raise AssertionError("missing state_revision accepted")
for bad, path in (("value=banana","/control/deep-red.enabled"),("value=0","/control/disclaimer.timeout"),
                  ("value=..%2F..%2Fetc","/control/auto-dst.zone")):
    try:
        urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:18091"+path+"?"+bad+"&state_revision="+str(rev_invalid), method="POST"), timeout=3)
    except urllib.error.HTTPError as e:
        assert e.code == 400, (path, bad, e.code)
    else:
        raise AssertionError(path+" accepted invalid value "+bad)
# Actions are run-only and must accept the revision handshake.
rev = json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))["state_revision"]
req = urllib.request.Request("http://127.0.0.1:18091/control/night-mode.identify-front?run=1&state_revision=" + rev, method="POST")
d = json.load(urllib.request.urlopen(req, timeout=3))
assert d["status"] == "applied", d
try:
    urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:18091/control/night-mode.cluster?value=1&state_revision=stale", method="POST"), timeout=3)
except urllib.error.HTTPError as e:
    assert e.code == 409, e.code
else:
    raise AssertionError("stale revision was accepted")
revb = json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))["state_revision"]
urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:18091/restore", method="POST"), timeout=3)
reva = json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))["state_revision"]
assert reva != revb, "restore did not advance state_revision"
rev_current = json.load(urllib.request.urlopen("http://127.0.0.1:18091/control/night-mode.cluster", timeout=3))["state_revision"]
for path, method in (("/control/not-a-control","GET"),("/control/not-a-control?value=1&state_revision="+str(rev_current),"POST"),("/reboot","POST")):
    try:
        urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:18091"+path, method=method), timeout=3)
    except urllib.error.HTTPError as e:
        assert e.code == 404, (path, e.code)
    else:
        raise AssertionError(path+" must not be served by tweaks-core")
req=urllib.request.Request("http://127.0.0.1:18091/set?cluster_fix=0", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["cluster_fix"] == 0
req=urllib.request.Request("http://127.0.0.1:18091/set?disclaimer_auto=0&disclaimer_timeout_ms=3000&auto_dst=0&dst_zone=Europe%2FDublin&ota_block=0", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["disclaimer_auto"] == 0 and d["disclaimer_timeout_ms"] == 3000
assert d["auto_dst"] == 0 and d["dst_zone"] == "Europe/Dublin" and d["ota_block"] == 0
# Disclaimer delay: 0 is valid, the rest is quantized to 0.25 s steps.
for val, expected in ((0,0),(250,250),(260,250),(9990,10000)):
    req=urllib.request.Request("http://127.0.0.1:18091/set?disclaimer_timeout_ms=%d" % val, method="POST")
    d=json.load(urllib.request.urlopen(req, timeout=3))
    assert d["disclaimer_timeout_ms"] == expected, (val, d)
# /set must not be able to point the root-exec'd helper at an arbitrary path,
# and a rejected key must not rewrite the config (mtime marker at epoch 0).
os.utime(cfg,(0,0))
req=urllib.request.Request("http://127.0.0.1:18091/set?can_service=/tmp/evil", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["can_service"] != "/tmp/evil", d
assert os.stat(cfg).st_mtime == 0, "rejected /set rewrote the config"
req=urllib.request.Request("http://127.0.0.1:18091/set?can_service=/rw_data/tweaks/bin/micom-send", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["can_service"] == "/rw_data/tweaks/bin/micom-send", d
req=urllib.request.Request("http://127.0.0.1:18091/restore", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["cluster_fix"] == 0 and d["infotainment_fix"] == 0
PY
kill "$pid" 2>/dev/null || true
wait "$pid" 2>/dev/null || true
trap 'rm -rf "$TMP"' EXIT

# ---- identify must not leave the display red after the window ends -----
# Daytime scenario: filter off, no projection -> night_on=0 -> the restore
# path (restore_main) must rewrite the CRTC to neutral once identify expires.
mkdir -p "$TMP/rw3"
cat > "$TMP/fake-persist-day" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=0"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:128:128"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:128:128"
    echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=0"
    ;;
esac
EOF
chmod +x "$TMP/fake-persist-day"
cat > "$TMP/rw3/config.conf" <<EOF
cluster_fix=0
infotainment_fix=1
main_crtc=1
poll_ms=300
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/fake-persist-day
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw3/tzdata_version
offline_status_path=$TMP/offline-day
dbus_send_path=$TMP/fake-dbus
EOF
echo 2026f > "$TMP/rw3/tzdata_version"
: > "$TMP/wrandr.log"
"$BIN" --rw-dir "$TMP/rw3" --port 18092 --no-dbus >/dev/null 2>&1 &
pid3=$!
i=0
while [ $i -lt 30 ]; do
    if python3 - "$TMP/rw3/status.json" <<'PY' 2>/dev/null
import json,sys
json.load(open(sys.argv[1]))
PY
    then break; fi
    i=$((i+1)); sleep 0.2
done
python3 - <<'PY'
import json,time,urllib.request
base="http://127.0.0.1:18092"
req=urllib.request.Request(base+"/identify?crtc=1&seconds=1", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["ok"] is True and d["crtc"] == 1, d
# wait for the identify window to expire and at least one more tick
time.sleep(2.0)
d=json.load(urllib.request.urlopen(base+"/status", timeout=3))
assert d["main_applied"] == 0, d
PY
kill "$pid3" 2>/dev/null || true
wait "$pid3" 2>/dev/null || true
# the wrandr log must show red first and end with the neutral restore
grep -q -- '--crtc=1 --brightness=255:0:0' "$TMP/wrandr.log"
last=$(grep -- '--crtc=1' "$TMP/wrandr.log" | tail -1)
test "$last" = "--crtc=1 --brightness=128:128:128"

# ---- deep red night mode ---------------------------------------------
# Projection active + filter off + deep_red=1: cluster CAN level must be 9
# (vendor max) and the front display gets the fixed deep-red brightness.
mkdir -p "$TMP/rw4"
cat > "$TMP/rw4/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
deep_red=1
poll_ms=1000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/fake-persist-night
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw4/tzdata_version
offline_status_path=$TMP/offline-dr
dbus_send_path=$TMP/fake-dbus
EOF
echo 2026f > "$TMP/rw4/tzdata_version"
echo 1 > "$TMP/rw4/projection_state"
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw4" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["deep_red"] == 1, d; assert d["blu_forced"] == 1, d; assert d["blu_level_sent"] == 9, d; assert d["night_forced"] == 1, d'
grep -q -- 'array:byte:0x06,0x3f int32:12 int32:4 int32:9' "$TMP/dbus.log"
grep -q -- '--crtc=1 --brightness=128:32:16' "$TMP/wrandr.log"
# toggle off: cluster level returns to the vehicle warmth (5), front display
# returns to the vehicle brightness
echo 0 > "$TMP/rw4/projection_state"
"$BIN" --rw-dir "$TMP/rw4" --set deep_red=0 >/dev/null
echo 1 > "$TMP/rw4/projection_state"
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw4" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["deep_red"] == 0, d; assert d["blu_level_sent"] == 5, d'
grep -q -- 'array:byte:0x06,0x3f int32:12 int32:4 int32:5' "$TMP/dbus.log"
grep -q -- '--crtc=1 --brightness=128:116:104' "$TMP/wrandr.log"
"$BIN" --rw-dir "$TMP/rw4" --set deep_red=1 >/dev/null   # leave it on for later blocks
echo 0 > "$TMP/rw4/projection_state"

# ---- micom CAN service ------------------------------------------------
# A configured, executable micom-send helper must be used instead of a plain
# dbus-send child: the vendor whitelists the sender executable basename
# (CANService), so only the helper reaches the cluster.
mkdir -p "$TMP/rw7"
cat > "$TMP/fake-can-service" <<EOF
#!/bin/sh
# SetCANFixedMicomRecv
case "\$1" in
fixed) : ;;
esac
printf '%s\n' "\$*" >> "$TMP/can.log"
exit 0
EOF
chmod +x "$TMP/fake-can-service"
cat > "$TMP/rw7/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
deep_red=1
poll_ms=1000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/fake-persist-night
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw7/tzdata_version
offline_status_path=$TMP/offline-dr
dbus_send_path=$TMP/fake-dbus
can_service=$TMP/fake-can-service
EOF
echo 2026f > "$TMP/rw7/tzdata_version"
echo 1 > "$TMP/rw7/projection_state"
: > "$TMP/can.log"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw7" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["blu_level_sent"] == 9, d; assert d["can_source"] == "service", d; assert d["can_service"].endswith("fake-can-service"), d'
grep -q '^fixed 0x06 0x3f 26 2 2$' "$TMP/can.log"
grep -q '^fixed 0x06 0x3f 12 4 9$' "$TMP/can.log"
! grep -q 'SetCANFixedMicomRecv' "$TMP/dbus.log"

# A missing helper path falls back to dbus-send and reports it.
sed -i "s|^can_service=.*|can_service=$TMP/rw7/missing|" "$TMP/rw7/config.conf"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw7" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["can_source"] == "dbus", d; assert d["blu_level_sent"] == 9, d'
grep -q 'SetCANFixedMicomRecv' "$TMP/dbus.log"

# An old raw-only helper (no fixed mode) must not be used: it would treat
# "fixed" as a raw array and exit 0, faking success.
cat > "$TMP/raw-only-helper" <<'EOF'
#!/bin/sh
# SetCANMicomRecv only
exit 0
EOF
chmod +x "$TMP/raw-only-helper"
sed -i "s|^can_service=.*|can_service=$TMP/raw-only-helper|" "$TMP/rw7/config.conf"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw7" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["can_source"] == "dbus", d; assert d["blu_level_sent"] == 9, d'
grep -q 'array:byte:0x06,0x3f int32:12 int32:4 int32:9' "$TMP/dbus.log"

# A CLI --set with an untrusted helper path must fail, not silently save.
cp "$TMP/rw7/config.conf" "$TMP/rw7/config.before"
if "$BIN" --rw-dir "$TMP/rw7" --set can_service=/tmp/evil >/dev/null 2>&1; then
    echo "invalid --set can_service accepted" >&2
    exit 1
fi
cmp -s "$TMP/rw7/config.conf" "$TMP/rw7/config.before" || {
    echo "invalid --set can_service rewrote the config" >&2
    exit 1
}

# BLF active (status=1, auto window around now) + deep_red=1 + no
# projection: deep red must apply without waiting for CarPlay, and the
# cluster status/level must be asserted.
nowmin=$(python3 -c 'import time; t=time.localtime(); print(t.tm_hour*60+t.tm_min)')
pstart=$(( (nowmin - 60 + 1440) % 1440 ))
pend=$(( (nowmin + 60) % 1440 ))
mkdir -p "$TMP/rw8"
cat > "$TMP/fake-persist-on" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_BLUE_LIGHT_START_TIME=$pstart"
    echo "APP_SETTING_DISP_BLUE_LIGHT_END_TIME=$pend"
    echo "APP_SETTING_DISP_BLUE_LIGHT_LAST_SETTING_MODE=0"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:128:128"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:116:104"
    ;;
esac
EOF
chmod +x "$TMP/fake-persist-on"
cat > "$TMP/rw8/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
deep_red=1
poll_ms=1000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/fake-persist-on
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw8/tzdata_version
offline_status_path=$TMP/offline-dr
dbus_send_path=$TMP/fake-dbus
can_service=$TMP/fake-can-service
EOF
echo 2026f > "$TMP/rw8/tzdata_version"
rm -f "$TMP/rw8/projection_state"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw8" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 1, d; assert d["blf_mode"] == 0, d; assert d["blf_in_window"] == 1, d; assert d["deep_red"] == 1, d; assert d["night_forced"] == 0, d; assert d["projection_active"] == 0, d; assert d["blu_status_sent"] == 2, d; assert d["blu_level_sent"] == 9, d; assert d["can_source"] == "service", d'
grep -q -- '--crtc=1 --brightness=128:32:16' "$TMP/wrandr.log"
grep -q '^fixed 0x06 0x3f 26 2 2$' "$TMP/can.log"
grep -q '^fixed 0x06 0x3f 12 4 9$' "$TMP/can.log"

# Auto mode outside the configured window: BLF is enabled (status=1) but not
# active now, so deep red and the cluster force must stay off.
nstart=$(( (nowmin + 120) % 1440 ))
nend=$(( (nowmin + 180) % 1440 ))
mkdir -p "$TMP/rw9"
cat > "$TMP/fake-persist-auto-off" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_BLUE_LIGHT_START_TIME=$nstart"
    echo "APP_SETTING_DISP_BLUE_LIGHT_END_TIME=$nend"
    echo "APP_SETTING_DISP_BLUE_LIGHT_LAST_SETTING_MODE=0"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:128:128"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:116:104"
    ;;
esac
EOF
chmod +x "$TMP/fake-persist-auto-off"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-auto-off|" "$TMP/rw8/config.conf" > "$TMP/rw9/config.conf"
echo 2026f > "$TMP/rw9/tzdata_version"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw9" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 0, d; assert d["blf_mode"] == 0, d; assert d["blf_in_window"] == 0, d; assert d["deep_red"] == 1, d; assert d["projection_active"] == 0, d; assert d["blu_status_sent"] == 0, d; assert d["blu_level_sent"] == 0, d'
! grep -q -- '--brightness=128:32:16' "$TMP/wrandr.log"
test ! -s "$TMP/can.log"

# Manual mode (last setting mode 1) uses the on/off state, not the schedule,
# so it still applies deep red even outside the auto window.
mkdir -p "$TMP/rw10"
sed 's/LAST_SETTING_MODE=0/LAST_SETTING_MODE=1/' "$TMP/fake-persist-auto-off" > "$TMP/fake-persist-manual"
chmod +x "$TMP/fake-persist-manual"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-manual|" "$TMP/rw8/config.conf" > "$TMP/rw10/config.conf"
echo 2026f > "$TMP/rw10/tzdata_version"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw10" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 1, d; assert d["blf_mode"] == 1, d; assert d["blf_in_window"] == 0, d; assert d["deep_red"] == 1, d; assert d["blu_level_sent"] == 9, d'
grep -q -- '--crtc=1 --brightness=128:32:16' "$TMP/wrandr.log"
grep -q '^fixed 0x06 0x3f 12 4 9$' "$TMP/can.log"

# Auto mode, status off, but the current time is inside the window:
# blf_in_window must still be true, while filter_active stays off.
mkdir -p "$TMP/rw11"
sed 's/STATUS=1/STATUS=0/' "$TMP/fake-persist-on" > "$TMP/fake-persist-disabled"
chmod +x "$TMP/fake-persist-disabled"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-disabled|" "$TMP/rw8/config.conf" > "$TMP/rw11/config.conf"
echo 2026f > "$TMP/rw11/tzdata_version"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw11" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 0, d; assert d["blf_mode"] == 0, d; assert d["blf_in_window"] == 1, d; assert d["blf_schedule_off"] == 0, d; assert d["projection_active"] == 0, d; assert d["blu_status_sent"] == 0, d'
! grep -q -- '--brightness=128:32:16' "$TMP/wrandr.log"
test ! -s "$TMP/can.log"

# A zero-length Auto window is invalid: fall back to the on/off flag.  This
# is explicit so an empty schedule cannot silently pin deep red forever.
mkdir -p "$TMP/rw12"
sed -e 's/START_TIME=.*/START_TIME=600/' -e 's/END_TIME=.*/END_TIME=600/' \
    "$TMP/fake-persist-on" > "$TMP/fake-persist-empty-window"
chmod +x "$TMP/fake-persist-empty-window"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-empty-window|" "$TMP/rw8/config.conf" > "$TMP/rw12/config.conf"
echo 2026f > "$TMP/rw12/tzdata_version"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw12" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 1, d; assert d["blf_mode"] == 0, d; assert d["blf_in_window"] == 0, d; assert d["blf_schedule_off"] == 0, d; assert d["blu_level_sent"] == 9, d'

# Empty/malformed schedule keys must not become 0/0; they are unknown (-1)
# and fall back to the on/off flag without a schedule claim.
mkdir -p "$TMP/rw13"
cat > "$TMP/fake-persist-malformed" <<'EOF'
#!/bin/sh
case "$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_BLUE_LIGHT_START_TIME="
    echo "APP_SETTING_DISP_BLUE_LIGHT_END_TIME="
    echo "APP_SETTING_DISP_BLUE_LIGHT_LAST_SETTING_MODE="
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:128:128"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:116:104"
    ;;
esac
EOF
chmod +x "$TMP/fake-persist-malformed"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-malformed|" "$TMP/rw8/config.conf" > "$TMP/rw13/config.conf"
echo 2026f > "$TMP/rw13/tzdata_version"
out=$("$BIN" --rw-dir "$TMP/rw13" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 1, d; assert d["blf_mode"] == -1, d; assert d["blf_start"] == -1, d; assert d["blf_end"] == -1, d; assert d["blf_in_window"] == 0, d; assert d["blf_schedule_off"] == 0, d'

# Projection outside the Auto window must not force night mode/deep red:
# the schedule is the effective user intent.
mkdir -p "$TMP/rw14"
sed "s|persist_helper=.*|persist_helper=$TMP/fake-persist-auto-off|" "$TMP/rw8/config.conf" > "$TMP/rw14/config.conf"
echo 2026f > "$TMP/rw14/tzdata_version"
echo 1 > "$TMP/rw14/projection_state"
: > "$TMP/can.log"
: > "$TMP/wrandr.log"
out=$("$BIN" --rw-dir "$TMP/rw14" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["projection_active"] == 1, d; assert d["filter_active"] == 0, d; assert d["blf_schedule_off"] == 1, d; assert d["night_forced"] == 0, d; assert d["blu_status_sent"] == 0, d'
! grep -q -- '--brightness=128:32:16' "$TMP/wrandr.log"
test ! -s "$TMP/can.log"

# ---- new controls: disclaimer, auto-DST, OTA block ---------------------
mkdir -p "$TMP/rw2" "$TMP/update2"
cat > "$TMP/rw2/persist" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:116:104"
    if [ ! -f "$TMP/dst_missing" ] || [ -f "$TMP/dst" ]; then
        echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=\$(cat "$TMP/dst" 2>/dev/null || echo 0)"
    fi
    echo "APP_SETTING_CLOCK_TIMEZONE=60"
    ;;
write)
    echo "\$2=\$3" >> "$TMP/persist-writes"
    [ "\$2" = "APP_SETTING_CLOCK_DAYLIGHTSAVETIME" ] && echo "\$3" > "$TMP/dst"
    echo "\$2=\$3"
    echo "verify=\$3"
    ;;
esac
EOF
chmod +x "$TMP/rw2/persist"
cat > "$TMP/fake-dbus" <<EOF
#!/bin/sh
echo "\$*" >> "$TMP/dbus.log"
echo "method return"
echo "   int32 0"
exit 0
EOF
chmod +x "$TMP/fake-dbus"
echo 'unix:path=/tmp/tweaks-test-bus' > "$TMP/session_bus"
echo 0 > "$TMP/dst"

cat > "$TMP/rw2/config.conf" <<EOF
cluster_fix=0
infotainment_fix=0
poll_ms=1000
disclaimer_auto=1
disclaimer_timeout_ms=4000
auto_dst=1
dst_zone=Europe/Amsterdam
dst_check_ms=60000
ota_block=0
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw2/persist
tzdata_dir=/usr/share/zoneinfo
zones_file=$TMP/rw2/zones.txt
tzdata_version_file=$TMP/rw2/tzdata_version
offline_status_path=$TMP/update2/offline_status
session_bus_file=$TMP/session_bus
dbus_send_path=$TMP/fake-dbus
EOF
echo "2026f" > "$TMP/rw2/tzdata_version"
echo "Europe/Amsterdam" > "$TMP/rw2/zones.txt"

winter=$(python3 -c 'import datetime; print(int(datetime.datetime(2026,1,15,tzinfo=datetime.timezone.utc).timestamp()))')
summer=$(python3 -c 'import datetime; print(int(datetime.datetime(2026,7,15,tzinfo=datetime.timezone.utc).timestamp()))')
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_active"] == 0, d'
test "$(cat "$TMP/dst")" = "0"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$summer")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_active"] == 1, d'
test "$(cat "$TMP/dst")" = "1"
grep -q 'APP_SETTING_CLOCK_DAYLIGHTSAVETIME=1' "$TMP/persist-writes"

# Custom mode (2) must be replaced with the expected flag, not rejected.
echo 2 > "$TMP/dst"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_state"] == "inactive", d; assert d["dst_raw"] == 0, d'
test "$(cat "$TMP/dst")" = "0"
echo 2 > "$TMP/dst"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$summer")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_state"] == "active", d; assert d["dst_raw"] == 1, d'
test "$(cat "$TMP/dst")" = "1"

# A missing key must be created, not treated as a fatal error.
rm -f "$TMP/dst"
touch "$TMP/dst_missing"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_state"] == "inactive", d'
test "$(cat "$TMP/dst")" = "0"
rm -f "$TMP/dst_missing"

# A helper that rejects the write must surface the PCL return code.
cat > "$TMP/rw2/persist-reject" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:116:104"
    echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=1"
    echo "APP_SETTING_CLOCK_TIMEZONE=60"
    ;;
write)
    echo "write_failed rc=-44 app=AppSetup"
    exit 4
    ;;
esac
EOF
chmod +x "$TMP/rw2/persist-reject"
sed -i "s|^persist_helper=.*|persist_helper=$TMP/rw2/persist-reject|" "$TMP/rw2/config.conf"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_state"] == "error", d; assert "rc=-44" in d["dst_error"], d'
grep -q "write FAILED" "$TMP/rw2/daemon.log"

# Failures are logged locally, flushed to a mounted stick, and closed out
# with a success line once the write works again.
grep -q "write FAILED" "$TMP/rw2/failures.log"
grep -q "rc=-44" "$TMP/rw2/failures.log"
test -f "$TMP/rw2/dst_write_failed"
mkdir -p "$TMP/usb"
TWEAKS_USB_DIR="$TMP/usb" "$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter" >/dev/null
test -f "$TMP/usb/tweaks_failures.log"
grep -q "write FAILED" "$TMP/usb/tweaks_failures.log"
sed -i "s|^persist_helper=.*|persist_helper=$TMP/rw2/persist|" "$TMP/rw2/config.conf"
echo 1 > "$TMP/dst"   # force one more real write through the good helper
TWEAKS_USB_DIR="$TMP/usb" "$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter" >/dev/null
grep -q "write ok after failures" "$TMP/rw2/failures.log"
grep -q "write ok after failures" "$TMP/usb/tweaks_failures.log"
test ! -f "$TMP/rw2/dst_write_failed"

# A same-session verify that still shows the old value must be reported as
# "did not persist" and land in the failure log, even when the write helper
# itself exited 0.
cat > "$TMP/rw2/persist-stale" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=1"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=5"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:116:104"
    echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=1"
    echo "APP_SETTING_CLOCK_TIMEZONE=60"
    ;;
write)
    echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=\$3"
    echo "verify=1"
    ;;
esac
EOF
chmod +x "$TMP/rw2/persist-stale"
sed -i "s|^persist_helper=.*|persist_helper=$TMP/rw2/persist-stale|" "$TMP/rw2/config.conf"
out=$("$BIN" --rw-dir "$TMP/rw2" --once --no-dbus --dst-at "$winter")
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["dst_state"] == "error", d; assert "did not persist" in d["dst_error"], d; assert "wrote 0" in d["dst_error"], d'
grep -q "did not persist" "$TMP/rw2/failures.log"
grep -q "did not persist" "$TMP/usb/tweaks_failures.log" 2>/dev/null || true
test -f "$TMP/rw2/dst_write_failed"
sed -i "s|^persist_helper=.*|persist_helper=$TMP/rw2/persist|" "$TMP/rw2/config.conf"

"$BIN" --rw-dir "$TMP/rw2" --set disclaimer_timeout_ms=0 >/dev/null
test "$(cat "$TMP/rw2/disclaimer_timeout_ms")" = "0"
"$BIN" --rw-dir "$TMP/rw2" --set disclaimer_timeout_ms=260 >/dev/null
test "$(cat "$TMP/rw2/disclaimer_timeout_ms")" = "250"
"$BIN" --rw-dir "$TMP/rw2" --set disclaimer_auto=0 >/dev/null
test "$(cat "$TMP/rw2/disclaimer_auto")" = "0"

"$BIN" --rw-dir "$TMP/rw2" --set ota_block=1 >/dev/null
test "$(cat "$TMP/update2/offline_status")" = "1"
test -f "$TMP/rw2/ota_block_owned"
grep -q 'setOFFlineMode int32:1' "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw2" --status --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["ota_block"] == 1'
"$BIN" --rw-dir "$TMP/rw2" --set ota_block=0 >/dev/null
test "$(cat "$TMP/update2/offline_status")" = "0"
test ! -f "$TMP/rw2/ota_block_owned"
grep -q 'setOFFlineMode int32:0' "$TMP/dbus.log"

# ---- legacy config migration (v1 defaults were zero-based) -------------
mkdir -p "$TMP/rw5"
cat > "$TMP/rw5/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=1
main_crtc=0
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw/missing-helper
dbus_send_path=$TMP/fake-dbus
EOF
out=$("$BIN" --rw-dir "$TMP/rw5" --status --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["main_crtc"] == 1, d; assert d["cluster_crtc"] == 2, d; assert d["config_version"] == 3, d'
grep -q '^config_version=3$' "$TMP/rw5/config.conf"
grep -q '^main_crtc=1$' "$TMP/rw5/config.conf"

# ---- deep red keeps cluster level 9 with the vehicle filter ON ---------
# (the ordinary night case: filter on, projection idle)
mkdir -p "$TMP/rw6"
cat > "$TMP/persist-state" <<EOF
#!/bin/sh
case "\$1" in
read)
    echo "APP_SETTING_DISP_BLUE_LIGHT_STATUS=\$(cat "$TMP/filter-state" 2>/dev/null || echo 1)"
    echo "APP_SETTING_DISP_BLUE_LIGHT_WARM_LEVEL=\$(cat "$TMP/level-state" 2>/dev/null || echo 5)"
    echo "APP_SETTING_DISP_GAMMA_R_G_B=128:116:104"
    echo "APP_SETTING_DISP_BRIGHTNESS_R_G_B=128:116:104"
    echo "APP_SETTING_CLOCK_DAYLIGHTSAVETIME=0"
    ;;
esac
EOF
chmod +x "$TMP/persist-state"
cat > "$TMP/rw6/config.conf" <<EOF
cluster_fix=1
infotainment_fix=1
cluster_crtc=2
main_crtc=1
deep_red=1
poll_ms=1000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/persist-state
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw6/tzdata_version
offline_status_path=$TMP/offline-dr2
dbus_send_path=$TMP/fake-dbus
EOF
echo 2026f > "$TMP/rw6/tzdata_version"
echo 1 > "$TMP/filter-state"
echo 5 > "$TMP/level-state"
rm -f "$TMP/rw6/projection_state"
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw6" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 1, d; assert d["deep_red"] == 1, d; assert d["blu_forced"] == 1, d; assert d["blu_level_sent"] == 9, d; assert d["night_forced"] == 0, d'
grep -q -- 'array:byte:0x06,0x3f int32:26 int32:2 int32:2' "$TMP/dbus.log"
grep -q -- 'array:byte:0x06,0x3f int32:12 int32:4 int32:9' "$TMP/dbus.log"
grep -q -- '--crtc=1 --brightness=128:32:16' "$TMP/wrandr.log"
test -f "$TMP/rw6/blu_forced"
test -f "$TMP/rw6/front_override"
grep -q '^crtc=1$' "$TMP/rw6/front_override"

# Deep red off while the filter is still on: release the level-9 override
# and restore the vehicle's own level and front brightness. The --set path
# runs a full tick, so its own JSON is the authoritative result.
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
out=$("$BIN" --rw-dir "$TMP/rw6" --set deep_red=0)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["deep_red"] == 0, d; assert d["blu_forced"] == 0, d; assert d["blu_level_sent"] == 5, d; assert d["blu_status_sent"] == 2, d'
grep -q -- 'array:byte:0x06,0x3f int32:12 int32:4 int32:5' "$TMP/dbus.log"
grep -q -- '--crtc=1 --brightness=128:116:104' "$TMP/wrandr.log"
test ! -f "$TMP/rw6/blu_forced"
# The front display is still owned by the ordinary night-mode tint.
test -f "$TMP/rw6/front_override"

# A crash-restart (markers left on disk, no in-memory state) must release
# the level-9 override and restore the front display from the marker.
echo 0 > "$TMP/filter-state"
echo 1 > "$TMP/rw6/projection_state"
"$BIN" --rw-dir "$TMP/rw6" --set deep_red=1 >/dev/null
test -f "$TMP/rw6/front_override"
test -f "$TMP/rw6/blu_forced"
sed -i 's/^deep_red=.*/deep_red=0/' "$TMP/rw6/config.conf"
: > "$TMP/wrandr.log"
: > "$TMP/dbus.log"
echo 0 > "$TMP/rw6/projection_state"
echo 0 > "$TMP/filter-state"
out=$("$BIN" --rw-dir "$TMP/rw6" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["filter_active"] == 0, d; assert d["main_applied"] == 0, d; assert d["front_override"] == 0, d; assert d["blu_forced"] == 0, d; assert d["blu_level_sent"] == 5, d; assert d["blu_status_sent"] == 1, d'
grep -q -- '--crtc=1 --brightness=128:128:128' "$TMP/wrandr.log"
test ! -f "$TMP/rw6/front_override"
test ! -f "$TMP/rw6/blu_forced"

# ---- texfat (Tuxera exFAT on the car) is detected as a USB stick -------
mkdir -p "$TMP/usb-texfat"
printf 'dev %s texfat rw 0 0\n' "$TMP/usb-texfat" > "$TMP/fake-mounts"
mkdir -p "$TMP/rw7"
cat > "$TMP/rw7/config.conf" <<EOF
cluster_fix=0
infotainment_fix=0
auto_dst=1
dst_zone=Europe/Amsterdam
dst_check_ms=60000
wrandr_path=$TMP/fake-wrandr
persist_helper=$TMP/rw2/persist-reject
tzdata_dir=/usr/share/zoneinfo
tzdata_version_file=$TMP/rw7/tzdata_version
offline_status_path=$TMP/offline-texfat
dbus_send_path=$TMP/fake-dbus
EOF
echo 2026f > "$TMP/rw7/tzdata_version"
echo 0 > "$TMP/dst"
TWEAKS_MOUNTS_FILE="$TMP/fake-mounts" "$BIN" --rw-dir "$TMP/rw7" --once --no-dbus --dst-at "$winter" >/dev/null
test -f "$TMP/usb-texfat/tweaks_failures.log"
grep -q 'write FAILED' "$TMP/usb-texfat/tweaks_failures.log"

# ---- /health carries a build id and config version ---------------------
"$BIN" --rw-dir "$TMP/rw6" --port 18093 --no-dbus >/dev/null 2>&1 &
pidh=$!
sleep 0.5
python3 - <<'PY'
import json,urllib.request
d=json.load(urllib.request.urlopen("http://127.0.0.1:18093/health", timeout=3))
assert d["ok"] is True and d["config_version"] == 3, d
assert d["build"], d
assert "smack" in d, d
PY
kill "$pidh" 2>/dev/null || true
wait "$pidh" 2>/dev/null || true

# ---- one-shot modes must not hang on an inherited stdin ----------------
mkfifo "$TMP/stdin-fifo"
(sleep 10 > "$TMP/stdin-fifo" &) 2>/dev/null
start=$(date +%s)
timeout 5 "$BIN" --rw-dir "$TMP/rw5" --status --no-dbus < "$TMP/stdin-fifo" >/dev/null
rc=$?
elapsed=$(($(date +%s) - start))
[ "$rc" -ne 124 ] || { echo "one-shot mode blocked on stdin" >&2; exit 1; }
[ "$elapsed" -lt 5 ] || { echo "one-shot mode too slow: ${elapsed}s" >&2; exit 1; }

# ---- identify only accepts the front display ---------------------------
"$BIN" --rw-dir "$TMP/rw3" --port 18094 --no-dbus >/dev/null 2>&1 &
pidi=$!
sleep 0.5
python3 - <<'PY'
import json,urllib.request,urllib.error
base="http://127.0.0.1:18094"
try:
    req=urllib.request.Request(base+"/identify?crtc=2&seconds=1", method="POST")
    urllib.request.urlopen(req, timeout=3)
    raise SystemExit("CRTC 2 identify must be rejected")
except urllib.error.HTTPError as e:
    assert e.code == 400, e
req=urllib.request.Request(base+"/identify?crtc=1&seconds=1", method="POST")
d=json.load(urllib.request.urlopen(req, timeout=3))
assert d["ok"] is True and d["crtc"] == 1, d
PY
kill "$pidi" 2>/dev/null || true
wait "$pidi" 2>/dev/null || true

# daemon.log is capped at 1 MiB (the unit redirects stderr into it).
dd if=/dev/zero of="$TMP/rw/daemon.log" bs=1024 count=1536 2>/dev/null
"$BIN" --rw-dir "$TMP/rw" --once --no-dbus >/dev/null
test "$(wc -c < "$TMP/rw/daemon.log")" -lt 1048576

# The cap never follows a symlinked log.
dd if=/dev/zero of="$TMP/rw/real-log" bs=1024 count=1536 2>/dev/null
ln -sf "$TMP/rw/real-log" "$TMP/rw/daemon.log"
"$BIN" --rw-dir "$TMP/rw" --once --no-dbus >/dev/null
test "$(wc -c < "$TMP/rw/real-log")" -gt 1048576

# ---- issue #28: one-shot modes must not run debloat helpers ------------
# A staged default-active debloat plugin under TWEAKS_TARGET_ROOT: read-only
# one-shot --status must cause zero helper invocations and zero debloat state
# writes, while daemon mode still reconciles (startup pass + loop cadence).
DEB="$TMP/debroot"
mkdir -p "$DEB/app/share/scourge/packages/tweaks-debloat-preload/bin"
cat > "$DEB/app/share/scourge/packages/tweaks-debloat-preload/bin/debloat-apply.sh" <<EOF
#!/bin/sh
echo "\$1" >> "$TMP/debloat-helper.log"
mkdir -p "\$DEBLOAT_STATE_DIR/preload"
: > "\$DEBLOAT_STATE_DIR/preload/applied"
exit 0
EOF
chmod +x "$DEB/app/share/scourge/packages/tweaks-debloat-preload/bin/debloat-apply.sh"
mkdir -p "$TMP/rw-deb"

out=$(TWEAKS_TARGET_ROOT="$DEB" "$BIN" --rw-dir "$TMP/rw-deb" --status --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["ok"] is True'
test ! -e "$TMP/debloat-helper.log" || { echo "--status invoked a debloat helper" >&2; exit 1; }
test ! -e "$TMP/rw-deb/debloat" || { echo "--status wrote debloat state" >&2; exit 1; }
test ! -e "$DEB/log_data/debloat-core.log" || { echo "--status wrote the debloat core log" >&2; exit 1; }

# --set and --once are one-shot modes too: neither owns debloat convergence,
# so they must not invoke helpers or write debloat state either.
mkdir -p "$TMP/rw-deb-set"
out=$(TWEAKS_TARGET_ROOT="$DEB" "$BIN" --rw-dir "$TMP/rw-deb-set" --set cluster_fix=0 --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["ok"] is True and d["cluster_fix"] == 0'
test ! -e "$TMP/debloat-helper.log" || { echo "--set invoked a debloat helper" >&2; exit 1; }
test ! -e "$TMP/rw-deb-set/debloat" || { echo "--set wrote debloat state" >&2; exit 1; }
test ! -e "$DEB/log_data/debloat-core.log" || { echo "--set wrote the debloat core log" >&2; exit 1; }
mkdir -p "$TMP/rw-deb-once"
out=$(TWEAKS_TARGET_ROOT="$DEB" "$BIN" --rw-dir "$TMP/rw-deb-once" --once --no-dbus)
echo "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); assert d["ok"] is True'
test ! -e "$TMP/debloat-helper.log" || { echo "--once invoked a debloat helper" >&2; exit 1; }
test ! -e "$TMP/rw-deb-once/debloat" || { echo "--once wrote debloat state" >&2; exit 1; }
test ! -e "$DEB/log_data/debloat-core.log" || { echo "--once wrote the debloat core log" >&2; exit 1; }

# Daemon mode keeps reconciling: the default-active helper runs and the core
# records the enabled state.
TWEAKS_TARGET_ROOT="$DEB" "$BIN" --rw-dir "$TMP/rw-deb" --port 18095 --no-dbus >/dev/null 2>&1 &
pidd=$!
i=0
while [ $i -lt 40 ]; do
    [ -f "$TMP/rw-deb/debloat/preload/state" ] && break
    i=$((i+1)); sleep 0.2
done
kill "$pidd" 2>/dev/null || true
wait "$pidd" 2>/dev/null || true
grep -q '^enable$' "$TMP/debloat-helper.log" || { echo "daemon mode did not reconcile debloat" >&2; exit 1; }
test "$(cat "$TMP/rw-deb/debloat/preload/state")" = "on" || { echo "daemon mode did not record debloat state" >&2; exit 1; }

# WS1b: the QML-facing loopback bridge to the manager control route.
sh "$HERE/test_bridge.sh"

echo "PASS: daemon smoke test"
