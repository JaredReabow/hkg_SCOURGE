#!/bin/sh
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
# Host-side M0 spike: run the receiver on the builder with the null renderer,
# advertise it on the LAN, and dump the coded mirror/audio bytes. This never
# runs on the head unit and does not touch the car.
#
# Usage: host_spike.sh [interface] [port]
#   interface defaults to the interface of the default route.
#   port defaults to 7100.
set -eu
HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
BIN="$ROOT/build/airplay-receiver"
IFACE=${1:-}
PORT=${2:-7100}
STATE="${AIRPLAY_SPIKE_DIR:-/tmp/scourge-airplay-spike}"

[ -x "$BIN" ] || {
    echo "build the receiver first: bash packages/airplay/scripts/build_rust.sh --fetch" >&2
    exit 1
}
if [ -z "$IFACE" ]; then
    IFACE=$(ip -4 route get 1.1.1.1 2>/dev/null | awk '{for (i=1;i<=NF;i++) if ($i=="dev") {print $(i+1); exit}}')
fi
[ -n "$IFACE" ] || {
    echo "cannot determine the LAN interface; pass it as the first argument" >&2
    exit 1
}
rm -rf "$STATE"
mkdir -p "$STATE"
cat > "$STATE/config.json" <<EOF
{
  "name": "SCOURGE AirPlay spike",
  "port": $PORT,
  "interface": "$IFACE",
  "bind": null,
  "surface_id": 4020,
  "display_width": 1920,
  "display_height": 720,
  "max_fps": 30,
  "refresh_rate": 60.0,
  "pin": null,
  "video": true,
  "audio": true,
  "hls": false,
  "h265": false,
  "video_policy": "always",
  "mdns": "builtin",
  "mdns_fallback": true,
  "helper_path": "$STATE/airplay-helper",
  "gst_launch": "/usr/bin/gst-launch-1.0",
  "lib_path": "/app/lib",
  "runtime_dir": "/var/run/user/root",
  "wayland_display": "wayland-0",
  "video_sink": "fakesink",
  "video_decoder": "avdec_h264",
  "force_aspect_ratio": true,
  "audio_sink": "",
  "audio_latency_ms": 250,
  "initial_volume": 0.5,
  "battery_status_file": "$STATE/battery.json",
  "policy_stale_ms": 5000,
  "http_bind": "127.0.0.1:8096",
  "data_dir": "$STATE",
  "trace_log": "$STATE/trace.log",
  "dump_video": "$STATE/video.h264",
  "dump_audio": "$STATE/audio.aac",
  "null_renderer": true,
  "feedback_timeout_secs": 15,
  "nohold": true
}
EOF
cat <<EOF
SCOURGE AirPlay host spike
  interface: $IFACE
  receiver:  http://127.0.0.1:8096/status
  dumps:     $STATE/video.h264 / $STATE/audio.aac
  log:       $STATE/receiver.log

On the iPhone: Control Center > Screen Mirroring > SCOURGE AirPlay spike.
This is a protocol/mirroring check only; it does not exercise mfxdecode/mfxsink,
ivi, the car audio path or the park gate. Stop with Ctrl+C.
EOF
exec "$BIN" --config "$STATE/config.json"
