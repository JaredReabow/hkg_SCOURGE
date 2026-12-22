#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""vcan integration: power-telemetryd -> abrp-forwarder -> mock HTTP server.
Skips cleanly if vcan0 is unavailable."""
from __future__ import annotations
import http.server
import json
import os
import shutil
import socket
import struct
import subprocess
import sys
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
ABRP = ROOT / "build" / "abrp-forwarder"
PT = REPO / "packages" / "power-telemetry" / "src" / "power-telemetryd"
IFACE = "vcan0"


class State:
    def __init__(self):
        self.requests = []
        self.lock = threading.Lock()


def make_handler(state):
    class H(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            n = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(n)
            with state.lock:
                state.requests.append((self.path, body))
            payload = b'{"status":"ok"}'
            self.send_response(200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
        def log_message(self, *args):
            pass
    return H


def free_port():
    s = socket.socket()
    s.bind(("127.0.0.1", 0))
    p = s.getsockname()[1]
    s.close()
    return p


def can_send(sock, can_id, data):
    sock.send(struct.pack("=IB3x8s", can_id, len(data), bytes(data)))


def wait_for(fn, timeout=6.0):
    end = time.time() + timeout
    last = None
    while time.time() < end:
        try:
            last = fn()
            if last:
                return last
        except Exception as e:
            last = e
        time.sleep(0.05)
    raise AssertionError(f"timeout: {last!r}")


def main():
    if subprocess.run(["ip", "link", "show", IFACE],
                      stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL).returncode != 0:
        print(f"SKIP: {IFACE} not available")
        return 0
    if not ABRP.exists() or not PT.exists():
        raise SystemExit("build power-telemetry and abrp before this test")
    tmp = Path(tempfile.mkdtemp(prefix="pt_abrp_it_"))
    feed_sock = tmp / "feed.sock"
    pt_port = free_port()
    status_port = free_port()
    state = State()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(state))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": "test-key", "user_token": "test-token",
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(tmp / "spool"), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(feed_sock), "cadence_driving_ms": 200,
        "status_port": status_port,
    }))
    os.chmod(cfg, 0o600)
    pt = subprocess.Popen(
        [str(PT), "--iface", IFACE, "--aux-iface", "", "--port", str(pt_port),
         "--socket", str(feed_sock), "--micom-bin", "/nonexistent",
         "--no-gps", "--sample-ms", "40"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    abrp = subprocess.Popen([str(ABRP), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    sub = None
    try:
        wait_for(lambda: (urllib.request.urlopen(
            f"http://127.0.0.1:{pt_port}/health", timeout=1).read() and True))
        wait_for(lambda: (urllib.request.urlopen(
            f"http://127.0.0.1:{status_port}/health", timeout=1).read() and True))
        sub = socket.socket(socket.AF_CAN, socket.SOCK_RAW, socket.CAN_RAW)
        sub.bind((IFACE,))
        end = time.time() + 1.8
        while time.time() < end:
            can_send(sub, 0x1AB, [0, 0, 0, 0, 0, 0x60, 0x39, 0])
            can_send(sub, 0x2FC, [0x0A, 0, 13, 0, 0, 0, 0, 162])
            can_send(sub, 0x326, [0xE9, 3, 0x33, 0, 0, 0, 0, 0])
            can_send(sub, 0x226, [0, 0, 0, 12, 0, 0, 0, 0])
            can_send(sub, 0x036, [0, 0, 0, 0, 0x05, 0, 0, 0])
            time.sleep(0.05)
        with state.lock:
            bodies = [json.loads(b) for _, b in state.requests]
        assert bodies, "no ABRP request"
        pts = [pt for b in bodies for pt in b["data"][0]["tlm_list"]]
        assert pts, bodies
        p = next((pt for pt in pts if "is_parked" in pt and "ext_temp" in pt
                  and "batt_temp" in pt and "speed" in pt and "soc" in pt), None)
        assert p is not None, pts
        assert abs(p["speed"] - 29.0) < 0.01, p
        assert abs(p["soc"] - 81.0) < 0.01, p
        assert p["batt_temp"] == 13.0, p
        assert p["ext_temp"] == 12.0, p
        assert p["is_parked"] is False, p
        assert "voltage" not in p and "current" not in p and "power" not in p, p
        st = json.loads(urllib.request.urlopen(
            f"http://127.0.0.1:{status_port}/status", timeout=2).read())
        assert st["feed_connected"] is True and st["coverage"]["submitted_slots"] >= 1, st
        print("power-telemetry -> abrp integration ok")
    finally:
        for proc in (abrp, pt):
            proc.terminate()
            try:
                proc.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc.kill()
        if sub is not None:
            sub.close()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
