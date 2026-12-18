#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""VM/vcan integration test for power-telemetryd push feed and HTTP snapshot.
Skips cleanly on a host without the vcan test interface."""
from __future__ import annotations
import ctypes
import json
import os
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
DAEMON = ROOT / "src" / "power-telemetryd"
IFACE = "vcan0"


class FeedRecord(ctypes.Structure):
    _fields_ = [
        ("magic", ctypes.c_uint32), ("version", ctypes.c_uint16),
        ("size", ctypes.c_uint16), ("seq", ctypes.c_uint32),
        ("valid_mask", ctypes.c_uint32),
        ("utc_ms", ctypes.c_int64), ("mono_ms", ctypes.c_int64),
        ("speed_kmh", ctypes.c_double), ("lat", ctypes.c_double),
        ("lon", ctypes.c_double), ("elevation_m", ctypes.c_double),
        ("heading_deg", ctypes.c_double), ("soc_pct", ctypes.c_double),
        ("batt_min_c", ctypes.c_double), ("batt_max_c", ctypes.c_double),
        ("batt_temp_b2_c", ctypes.c_double), ("batt_temp_b4_c", ctypes.c_double),
        ("hv_voltage_v", ctypes.c_double), ("hv_current_a", ctypes.c_double),
        ("hv_power_kw", ctypes.c_double), ("outside_temp_c", ctypes.c_double),
        ("charge_kw", ctypes.c_double),
        ("gear", ctypes.c_int32), ("precond_raw", ctypes.c_int32),
        ("batt_cond", ctypes.c_int32), ("door_state", ctypes.c_int32),
        ("door_warn", ctypes.c_int32), ("door_opt", ctypes.c_int32),
        ("ready", ctypes.c_int32), ("utility", ctypes.c_int32),
        ("cable", ctypes.c_int32), ("charging", ctypes.c_int32),
        ("parked", ctypes.c_int32), ("factory_nav", ctypes.c_int32),
        ("raw_2fc", ctypes.c_uint8 * 8), ("raw_gear", ctypes.c_uint8 * 8),
        ("raw_cluster", ctypes.c_uint8 * 8),
        ("has_raw_2fc", ctypes.c_uint8), ("has_raw_gear", ctypes.c_uint8),
        ("has_raw_cluster", ctypes.c_uint8),
        ("reserved", ctypes.c_uint8 * 5),
        ("temp_source", ctypes.c_uint8 * 24),
        ("src_speed_ms", ctypes.c_int64), ("src_gps_ms", ctypes.c_int64),
        ("src_soc_ms", ctypes.c_int64), ("src_temp_ms", ctypes.c_int64),
        ("src_outside_ms", ctypes.c_int64), ("src_charge_ms", ctypes.c_int64),
        ("src_charge_kw_ms", ctypes.c_int64), ("src_gear_ms", ctypes.c_int64),
        ("src_precond_ms", ctypes.c_int64), ("src_batt_cond_ms", ctypes.c_int64),
        ("src_door_ms", ctypes.c_int64), ("src_ready_ms", ctypes.c_int64),
        ("src_utility_ms", ctypes.c_int64), ("src_cluster_ms", ctypes.c_int64),
    ]


def can_send(sock, can_id, data):
    sock.send(struct.pack("=IB3x8s", can_id, len(data), bytes(data)))


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def main():
    if subprocess.run(["ip", "link", "show", IFACE],
                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
        print(f"skip: {IFACE} not available (run in VM with vcan)")
        return 0
    if not DAEMON.exists():
        raise SystemExit(f"missing {DAEMON}; build power-telemetry first")
    tmp = Path(tempfile.mkdtemp(prefix="pt_test_"))
    sock_path = tmp / "feed.sock"
    port = free_port()
    proc = subprocess.Popen(
        [str(DAEMON), "--iface", IFACE, "--aux-iface", "",
         "--port", str(port), "--socket", str(sock_path),
         "--micom-bin", "/nonexistent", "--no-gps", "--sample-ms", "50"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        for _ in range(50):
            if sock_path.exists():
                break
            time.sleep(0.05)
        assert sock_path.exists(), "feed socket not created"
        sub = socket.socket(socket.AF_CAN, socket.SOCK_RAW, socket.CAN_RAW)
        sub.bind((IFACE,))
        cli = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
        cli.settimeout(2)
        cli.connect(str(sock_path))
        time.sleep(0.1)
        can_send(sub, 0x2FC, [0x0A, 0, 13, 0, 0, 0, 0, 162])   # 81% SoC, 13 C
        can_send(sub, 0x1AB, [0, 0, 0, 0, 0, 0x60, 0x39, 0])    # 29 km/h
        can_send(sub, 0x326, [0xE9, 3, 0x33, 0x14, 1, 0, 0x72, 1])
        can_send(sub, 0x30E, [0, 0, 0x30, 0x06, 0x21, 0, 0x61, 0x06])
        can_send(sub, 0x226, [0, 0, 0, 12, 0, 0, 0, 0])
        deadline = time.time() + 3
        rec = None
        while time.time() < deadline:
            raw = cli.recv(ctypes.sizeof(FeedRecord))
            if len(raw) != ctypes.sizeof(FeedRecord):
                continue
            r = FeedRecord.from_buffer_copy(raw)
            if r.magic == 0x31544650 and r.version == 1 and r.size == ctypes.sizeof(FeedRecord):
                rec = r
                if (r.valid_mask & ((1 << 0) | (1 << 4) | (1 << 5) | (1 << 15) | (1 << 8))) == ((1 << 0) | (1 << 4) | (1 << 5) | (1 << 15) | (1 << 8)):
                    break
        assert rec is not None, "no valid feed record"
        assert abs(rec.speed_kmh - 29.0) < 0.01, rec.speed_kmh
        assert abs(rec.soc_pct - 81.0) < 0.01, rec.soc_pct
        assert rec.batt_min_c == 13.0
        assert rec.outside_temp_c == 12.0
        assert rec.charge_kw == 97.0
        assert rec.charging == 1 and rec.cable == 1
        assert rec.hv_voltage_v == 0.0  # no fabricated HV field
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/status", timeout=2) as resp:
            st = json.loads(resp.read().decode())
        assert st["ok"] is True and st["can0_open"] is True
        assert st["subscribers"] >= 1
        with urllib.request.urlopen(f"http://127.0.0.1:{port}/snapshot", timeout=2) as resp:
            snap = json.loads(resp.read().decode())
        assert abs(snap["speed_kmh"] - 29.0) < 0.01
        assert abs(snap["soc_pct"] - 81.0) < 0.01
        assert snap["charging"] is True
        assert snap["valid"] & (1 << 6) == 0  # max cell temp unavailable
        assert sorted(p.name for p in tmp.iterdir()) == ["feed.sock"], list(tmp.iterdir())
        print("power-telemetry feed + HTTP tests ok")
        sub.close()
        cli.close()
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
        import shutil
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
