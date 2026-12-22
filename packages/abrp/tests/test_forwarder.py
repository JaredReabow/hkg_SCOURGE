#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host-side ABRP forwarder tests with mock feed and mock HTTP server."""
from __future__ import annotations
import ctypes
import http.server
import json
import os
import shutil
import socket
import subprocess
import tempfile
import threading
import time
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
REPO = ROOT.parents[1]
BIN = ROOT / "build" / "abrp-forwarder"
API_KEY = "test-api-key-SECRET"
USER_TOKEN = "test-user-token-SECRET"

VALID_SPEED = 1 << 0
VALID_GPS = 1 << 1
VALID_ELEVATION = 1 << 2
VALID_HEADING = 1 << 3
VALID_SOC = 1 << 4
VALID_TEMP_MIN = 1 << 5
VALID_OUTSIDE = 1 << 8
VALID_GEAR = 1 << 10
VALID_CHARGING = 1 << 15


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


assert ctypes.sizeof(FeedRecord) == 368, ctypes.sizeof(FeedRecord)


class Point(ctypes.Structure):
    _fields_ = [
        ("utc_ms", ctypes.c_int64), ("valid_mask", ctypes.c_uint32),
        ("seq", ctypes.c_uint32),
        ("speed_kmh", ctypes.c_double), ("lat", ctypes.c_double),
        ("lon", ctypes.c_double), ("elevation_m", ctypes.c_double),
        ("heading_deg", ctypes.c_double), ("soc_pct", ctypes.c_double),
        ("batt_min_c", ctypes.c_double), ("outside_temp_c", ctypes.c_double),
        ("charge_kw", ctypes.c_double), ("hv_voltage_v", ctypes.c_double),
        ("hv_current_a", ctypes.c_double), ("hv_power_kw", ctypes.c_double),
        ("gear", ctypes.c_int32), ("ready", ctypes.c_int32),
        ("charging", ctypes.c_int32), ("parked", ctypes.c_int32),
        ("driving_slot", ctypes.c_uint8), ("reserved", ctypes.c_uint8 * 3),
    ]


class SpoolRecord(ctypes.Structure):
    _fields_ = [
        ("magic", ctypes.c_uint32), ("version", ctypes.c_uint16),
        ("size", ctypes.c_uint16), ("point", Point),
    ]


class MockState:
    def __init__(self):
        self.fail = False
        self.delay_s = 0.0
        self.requests = []
        self.lock = threading.Lock()


def make_handler(state: MockState):
    class Handler(http.server.BaseHTTPRequestHandler):
        def do_POST(self):
            n = int(self.headers.get("Content-Length", "0"))
            body = self.rfile.read(n)
            with state.lock:
                state.requests.append((self.path, body, state.fail))
                fail = state.fail
                delay = state.delay_s
                state.delay_s = 0.0
            if delay > 0:
                time.sleep(delay)
            if fail:
                payload = b'{"status":"error"}'
            else:
                payload = b'{"status":"ok"}'
            self.send_response(500 if fail else 200)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(payload)))
            self.end_headers()
            self.wfile.write(payload)
        def log_message(self, *args):
            pass
    return Handler


def record(seq: int, speed: float, soc: float, park: bool = False) -> bytes:
    now_ms = int(time.time() * 1000)
    r = FeedRecord()
    r.magic = 0x31544650
    r.version = 1
    r.size = ctypes.sizeof(FeedRecord)
    r.seq = seq
    mask = VALID_SPEED | VALID_GPS | VALID_ELEVATION | VALID_HEADING | \
           VALID_SOC | VALID_TEMP_MIN | VALID_OUTSIDE | VALID_GEAR
    r.valid_mask = mask
    r.utc_ms = now_ms
    r.mono_ms = int(time.monotonic() * 1000)
    r.speed_kmh = speed
    r.lat = 45.0
    r.lon = 10.0
    r.elevation_m = 48.0
    r.heading_deg = 292.0
    r.soc_pct = soc
    r.batt_min_c = 13.0
    r.outside_temp_c = 12.0
    r.gear = 0 if park else 5
    r.parked = 1 if park else 0
    r.temp_source = (ctypes.c_uint8 * 24)(*b"0x2FC b2")
    return bytes(r)


def http_json(port: int, path: str):
    with urllib.request.urlopen(f"http://127.0.0.1:{port}{path}", timeout=2) as r:
        return json.loads(r.read().decode())


def start_feed(sock_path: Path):
    if sock_path.exists():
        sock_path.unlink()
    srv = socket.socket(socket.AF_UNIX, socket.SOCK_SEQPACKET)
    srv.bind(str(sock_path))
    srv.listen(4)
    return srv


def wait_for(fn, timeout=5.0):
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
    raise AssertionError(f"timeout; last={last!r}")


def main():
    if not BIN.exists():
        raise SystemExit(f"missing {BIN}; run packages/abrp/scripts/build_rust.sh")
    tmp = Path(tempfile.mkdtemp(prefix="abrp_test_"))
    feed_sock = tmp / "feed.sock"
    spool_dir = tmp / "spool"
    metrics_path = tmp / "metrics.json"
    config_path = tmp / "config.json"
    feed_srv = start_feed(feed_sock)

    state = MockState()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(state))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()

    status_port = 18099
    cfg = {
        "api_key": API_KEY,
        "user_token": USER_TOKEN,
        "car_model": "test:car",
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(spool_dir),
        "metrics_path": str(metrics_path),
        "feed_socket": str(feed_sock),
        "cadence_driving_ms": 200,
        "cadence_charging_ms": 500,
        "cadence_parked_ms": 1000,
        "memory_max_points": 2,
        "spool_max_bytes": 1024,
        "segment_bytes": 512,
        "status_port": status_port,
    }
    config_path.write_text(json.dumps(cfg))
    os.chmod(config_path, 0o600)

    out = subprocess.check_output([str(BIN), "--config", str(config_path), "--check-config"], text=True)
    assert "config=ok" in out
    assert API_KEY not in out and USER_TOKEN not in out
    bad = tmp / "bad.json"
    bad.write_text(json.dumps(cfg))
    os.chmod(bad, 0o644)
    rc = subprocess.run([str(BIN), "--config", str(bad), "--check-config"],
                        capture_output=True, text=True)
    assert rc.returncode != 0 and "0600" in rc.stdout, rc.stdout
    os.chmod(bad, 0o600)
    bad.write_text(json.dumps(cfg) + "trailing")
    rc = subprocess.run([str(BIN), "--config", str(bad), "--check-config"],
                        capture_output=True, text=True)
    assert rc.returncode != 0, rc.stdout

    proc = subprocess.Popen([str(BIN), "--config", str(config_path)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    conn = None
    try:
        wait_for(lambda: http_json(status_port, "/health")["ok"])

        def connect_feed():
            nonlocal conn
            if conn is None:
                feed_srv.settimeout(3.0)
                conn, _ = feed_srv.accept()
                conn.settimeout(2.0)
            return conn

        def send(seq, speed, soc, park=False):
            connect_feed().send(record(seq, speed, soc, park))

        # Healthy driving: live points are POSTed, no spool files are created.
        for i in range(15):
            send(i, 50.0, 78.5)
            time.sleep(0.04)
        st = wait_for(lambda: (lambda s: s if s["coverage"]["submitted_slots"] >= 2 else None)(
            http_json(status_port, "/status")))
        assert st["feed_connected"] is True
        assert st["points"]["sent"] >= 2
        assert st["coverage"]["driving_slots"] >= st["coverage"]["submitted_slots"] >= 2
        assert not spool_dir.exists() or not list(spool_dir.glob("seg-*.bin"))
        assert not metrics_path.exists(), "healthy driving must not write metrics yet"
        with state.lock:
            assert len(state.requests) >= 2
            for path, body, _ in state.requests:
                assert "api_key=" in path
                data = json.loads(body.decode())
                assert data["data"][0]["token"] == USER_TOKEN
                assert data["data"][0]["tlm_list"]
                point = data["data"][0]["tlm_list"][0]
                assert point["utc"] > 0 and point["soc"] == 78.5
                assert point["car_model"] == "test:car"
                assert point["speed"] > 0
                assert "voltage" not in point  # no fabricated HV fields
        print("healthy live path ok")

        # Outage/backpressure: memory fills, spool segments are written, then
        # drain on recovery with <=10 points per POST.
        with state.lock:
            state.fail = True
            state.requests.clear()
        for i in range(120):
            send(100 + i, 55.0, 70.0)
            time.sleep(0.03)
        st = wait_for(lambda: (lambda s: s if s["queue"]["spool_records_bytes"] > 0 else None)(
            http_json(status_port, "/status")))
        assert st["points"]["failed"] > 0
        st = wait_for(lambda: (lambda s: s if s["points"]["dropped"] > 0 else None)(
            http_json(status_port, "/status")))
        assert st["queue"]["spool_records_bytes"] <= st["queue"]["spool_max_bytes"], st
        assert st["queue"]["spool_max_bytes"] == 1024, st
        segs = list(spool_dir.glob("seg-*.bin"))
        assert segs, "expected spool segments during outage"
        assert len(segs) >= 2, f"expected segment rotation, got {segs}"
        with state.lock:
            state.fail = False
        st = wait_for(lambda: (lambda s: s if s["queue"]["spool_records_bytes"] == 0
                               and s["queue"]["memory"] == 0 else None)(
            http_json(status_port, "/status")), timeout=8)
        assert st["coverage"]["submitted_slots"] >= 2
        with state.lock:
            ok_reqs = [(p, b) for p, b, fail in state.requests if not fail]
        assert ok_reqs
        assert max(len(json.loads(b)["data"][0]["tlm_list"]) for _, b in ok_reqs) <= 10
        print("outage spool + drain ok")

        # Parked mode emits a point and persists metrics only when leaving
        # driving / on clean shutdown.
        send(500, 0.0, 70.0, park=True)
        time.sleep(0.5)
        st = http_json(status_port, "/status")
        assert st["mode"] in ("parked", "other")
        proc.terminate()
        proc.wait(timeout=3)
        assert metrics_path.exists()
        m = json.loads(metrics_path.read_text())
        assert m["driving_slots"] >= 2 and m["submitted_slots"] >= 2
        print("parked + metrics persistence ok")
    finally:
        if proc.poll() is None:
            proc.kill(); proc.wait()
        if conn is not None:
            conn.close()
        feed_srv.close()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)
    print("abrp forwarder tests ok")


def spool_recovery_test() -> None:
    """A crash-partial trailing record must not wedge spool draining."""
    tmp = Path(tempfile.mkdtemp(prefix="abrp_recover_"))
    conflict = MockState()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(conflict))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    spool_dir = tmp / "spool"
    spool_dir.mkdir()
    brec = SpoolRecord()
    brec.magic = 0x31525041  # "APR1"
    brec.version = 1
    brec.size = ctypes.sizeof(SpoolRecord)
    brec.point.utc_ms = int(time.time() * 1000)
    brec.point.valid_mask = VALID_SPEED | VALID_SOC
    brec.point.seq = 7
    brec.point.speed_kmh = 42.0
    brec.point.soc_pct = 55.5
    seg = spool_dir / "seg-00000000000000000001.bin"
    seg.write_bytes(bytes(brec) + b"\xde\xad\xbe")  # partial tail
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": "test-key", "user_token": "test-token",
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(spool_dir), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(tmp / "missing.sock"), "status_port": 18199,
    }))
    os.chmod(cfg, 0o600)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        wait_for(lambda: (lambda s: s if s["queue"]["spool_records_bytes"] == 0
                          and s["points"]["sent"] == 1 else None)(
            http_json(18199, "/status")))
        assert not seg.exists(), "drained segment was not removed"
        with conflict.lock:
            point = json.loads(conflict.requests[0][1])["data"][0]["tlm_list"][0]
        assert point["soc"] == 55.5 and point["speed"] == 42.0, point
        print("partial spool recovery ok")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


def defaults_test() -> None:
    """The default offline-spool path and 25 MiB cap are the log_data defaults."""
    tmp = Path(tempfile.mkdtemp(prefix="abrp_defaults_"))
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": "test-key", "user_token": "test-token",
        "api_url": "http://127.0.0.1:9/1/tlm/bulk",
        "feed_socket": str(tmp / "missing.sock"), "status_port": 18200,
    }))
    os.chmod(cfg, 0o600)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    try:
        st = wait_for(lambda: http_json(18200, "/status"))
        assert st["paths"]["spool_dir"] == "/log_data/scourge/abrp/spool", st
        assert st["paths"]["metrics_path"] == "/log_data/scourge/abrp/metrics.json", st
        assert st["queue"]["spool_max_bytes"] == 25 * 1024 * 1024, st
        assert st["cadence_ms"]["driving"] == 3000, st
        print("default storage paths + 3 s cadence + 25 MiB cap ok")
    finally:
        proc.terminate()
        try:
            proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            proc.kill()
        shutil.rmtree(tmp, ignore_errors=True)


def stall_no_duplicates_test() -> None:
    """A slow POST must not replay one feed sample as duplicate points."""
    tmp = Path(tempfile.mkdtemp(prefix="abrp_stall_"))
    feed_sock = tmp / "feed.sock"
    feed_srv = start_feed(feed_sock)
    state = MockState()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(state))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    status_port = 18300
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": API_KEY, "user_token": USER_TOKEN,
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(tmp / "spool"), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(feed_sock), "cadence_driving_ms": 200,
        "memory_max_points": 100, "status_port": status_port,
    }))
    os.chmod(cfg, 0o600)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    conn = None
    try:
        wait_for(lambda: http_json(status_port, "/health")["ok"])
        state.delay_s = 1.0
        feed_srv.settimeout(3.0)
        conn, _ = feed_srv.accept()
        conn.settimeout(2.0)
        # Keep feeding while the daemon blocks in its first POST.
        end = time.time() + 1.8
        seq = 0
        while time.time() < end:
            conn.send(record(seq, 50.0 + seq * 0.01, 70.0))
            seq += 1
            time.sleep(0.05)
        st = wait_for(lambda: (lambda s: s if s["points"]["sent"] >= 2 else None)(
            http_json(status_port, "/status")), timeout=5)
        cov = st["coverage"]
        assert cov["submitted_slots"] <= cov["collected_slots"] <= cov["driving_slots"], st
        assert cov["collected_slots"] < cov["driving_slots"], st
        points = []
        with state.lock:
            for _, body, fail in state.requests:
                if not fail:
                    points.extend(json.loads(body)["data"][0]["tlm_list"])
        encoded = [json.dumps(p, sort_keys=True) for p in points]
        assert len(points) >= 2, points
        assert len(encoded) == len(set(encoded)), f"duplicate points after stall: {points}"
        print("stalled POST duplicate suppression ok")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        if conn is not None:
            conn.close()
        feed_srv.close()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


def stale_sample_fresh_receipt_test() -> None:
    """A recently-received but stale sample must not be treated as fresh.

    Regression: freshness used only the receipt time (latest_rx), so a
    record with an old utc_ms delivered just now was considered fresh.
    """
    if not BIN.exists():
        raise SystemExit(f"missing {BIN}; run packages/abrp/scripts/build_rust.sh")
    tmp = Path(tempfile.mkdtemp(prefix="abrp_stale_"))
    feed_sock = tmp / "feed.sock"
    feed_srv = start_feed(feed_sock)
    state = MockState()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(state))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    status_port = 18400
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": API_KEY, "user_token": USER_TOKEN,
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(tmp / "spool"), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(feed_sock), "cadence_driving_ms": 200,
        "status_port": status_port,
    }))
    os.chmod(cfg, 0o600)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    conn = None
    try:
        wait_for(lambda: http_json(status_port, "/health")["ok"])
        feed_srv.settimeout(3.0)
        conn, _ = feed_srv.accept()
        conn.settimeout(2.0)

        # Send a record whose sample timestamp is 60 s old but which arrives
        # right now (fresh receipt).  The forwarder must not treat it as
        # fresh driving data.
        stale = FeedRecord()
        stale.magic = 0x31544650
        stale.version = 1
        stale.size = ctypes.sizeof(FeedRecord)
        stale.seq = 1
        stale.valid_mask = VALID_SPEED | VALID_GPS | VALID_SOC | VALID_GEAR
        stale.utc_ms = int(time.time() * 1000) - 60_000  # 60 s old
        stale.mono_ms = int(time.monotonic() * 1000) - 60_000
        stale.speed_kmh = 50.0
        stale.lat = 45.0
        stale.lon = 10.0
        stale.soc_pct = 78.5
        stale.gear = 5
        stale.parked = 0
        conn.send(bytes(stale))
        time.sleep(0.5)
        st = http_json(status_port, "/status")
        assert st["mode"] == "other", f"stale sample treated as fresh: {st}"
        assert st["coverage"]["driving_slots"] == 0, st
        assert st["points"]["sent"] == 0, st

        # Now send a genuinely fresh record; it must be accepted.
        for i in range(10):
            conn.send(record(100 + i, 50.0, 78.5))
            time.sleep(0.04)
        st = wait_for(lambda: (lambda s: s if s["coverage"]["submitted_slots"] >= 1 else None)(
            http_json(status_port, "/status")), timeout=5)
        assert st["mode"] == "driving", st
        print("stale sample + fresh receipt rejected ok")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        if conn is not None:
            conn.close()
        feed_srv.close()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


def nan_inf_fields_test() -> None:
    """NaN/inf numeric fields must be omitted from emitted JSON, which must
    still parse cleanly."""
    if not BIN.exists():
        raise SystemExit(f"missing {BIN}; run packages/abrp/scripts/build_rust.sh")
    tmp = Path(tempfile.mkdtemp(prefix="abrp_nan_"))
    feed_sock = tmp / "feed.sock"
    feed_srv = start_feed(feed_sock)
    state = MockState()
    httpd = http.server.ThreadingHTTPServer(("127.0.0.1", 0), make_handler(state))
    api_port = httpd.server_address[1]
    threading.Thread(target=httpd.serve_forever, daemon=True).start()
    status_port = 18401
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": API_KEY, "user_token": USER_TOKEN,
        "api_url": f"http://127.0.0.1:{api_port}/1/tlm/bulk",
        "spool_dir": str(tmp / "spool"), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(feed_sock), "cadence_driving_ms": 200,
        "status_port": status_port,
    }))
    os.chmod(cfg, 0o600)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    conn = None
    try:
        wait_for(lambda: http_json(status_port, "/health")["ok"])
        feed_srv.settimeout(3.0)
        conn, _ = feed_srv.accept()
        conn.settimeout(2.0)

        # Record with NaN lat, inf speed, -inf soc, NaN batt_temp.
        r = FeedRecord()
        r.magic = 0x31544650
        r.version = 1
        r.size = ctypes.sizeof(FeedRecord)
        r.seq = 1
        r.valid_mask = (VALID_SPEED | VALID_GPS | VALID_ELEVATION | VALID_HEADING |
                        VALID_SOC | VALID_TEMP_MIN | VALID_OUTSIDE | VALID_GEAR)
        now_ms = int(time.time() * 1000)
        r.utc_ms = now_ms
        r.mono_ms = int(time.monotonic() * 1000)
        r.speed_kmh = float("inf")
        r.lat = float("nan")
        r.lon = 10.0
        r.elevation_m = 48.0
        r.heading_deg = 292.0
        r.soc_pct = float("-inf")
        r.batt_min_c = float("nan")
        r.outside_temp_c = 12.0
        r.gear = 0
        r.parked = 1
        for i in range(10):
            r.seq = i
            conn.send(bytes(r))
            time.sleep(0.04)

        st = wait_for(lambda: (lambda s: s if s["points"]["sent"] >= 1 else None)(
            http_json(status_port, "/status")), timeout=5)
        with state.lock:
            assert state.requests, "no requests received"
            for path, body, fail in state.requests:
                if fail:
                    continue
                text = body.decode()
                # No non-finite literals may appear in the JSON text.
                assert "NaN" not in text and "Infinity" not in text, text
                assert ":nan" not in text and ":inf" not in text, text
                data = json.loads(text)  # must parse cleanly
                for pt in data["data"][0]["tlm_list"]:
                    # Non-finite fields are omitted; finite ones remain.
                    assert "lat" not in pt and "lon" not in pt, pt
                    assert "speed" not in pt, pt
                    assert "soc" not in pt, pt
                    assert "batt_temp" not in pt, pt
                    assert pt.get("ext_temp") == 12.0, pt
                    assert pt.get("elevation") == 48.0, pt
                    assert pt.get("heading") == 292.0, pt
                    assert pt.get("utc", 0) > 0, pt
        print("NaN/inf fields omitted, JSON parses ok")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        if conn is not None:
            conn.close()
        feed_srv.close()
        httpd.shutdown()
        httpd.server_close()
        shutil.rmtree(tmp, ignore_errors=True)


def tls_stall_bounded_test() -> None:
    """A stalling TLS helper must fail within the end-to-end deadline,
    not hang the forwarder forever.

    Uses ABRP_OPENSSL to substitute a fake openssl that accepts the
    connection, never reads stdin, and never exits.
    """
    if not BIN.exists():
        raise SystemExit(f"missing {BIN}; run packages/abrp/scripts/build_rust.sh")
    tmp = Path(tempfile.mkdtemp(prefix="abrp_tlsstall_"))
    feed_sock = tmp / "feed.sock"
    feed_srv = start_feed(feed_sock)

    # Fake openssl: sleep forever without reading stdin or writing stdout.
    fake_openssl = tmp / "fake_openssl.sh"
    fake_openssl.write_text("#!/bin/sh\nexec sleep 999\n")
    os.chmod(fake_openssl, 0o755)

    # Local TCP server that accepts but never responds (simulates a stalled
    # TLS endpoint).  The fake openssl never even connects, but this also
    # exercises the case where the helper does connect and stalls.
    stall_srv = socket.socket(socket.AF_INET, socket.SOCK_STREAM)
    stall_srv.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
    stall_srv.bind(("127.0.0.1", 0))
    stall_srv.listen(4)
    stall_port = stall_srv.getsockname()[1]

    status_port = 18402
    cfg = tmp / "config.json"
    cfg.write_text(json.dumps({
        "api_key": API_KEY, "user_token": USER_TOKEN,
        "api_url": f"https://127.0.0.1:{stall_port}/1/tlm/bulk",
        "spool_dir": str(tmp / "spool"), "metrics_path": str(tmp / "metrics.json"),
        "feed_socket": str(feed_sock), "cadence_driving_ms": 200,
        "status_port": status_port,
    }))
    os.chmod(cfg, 0o600)
    env = dict(os.environ)
    env["ABRP_OPENSSL"] = str(fake_openssl)
    proc = subprocess.Popen([str(BIN), "--config", str(cfg)],
                            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                            env=env)
    conn = None
    try:
        wait_for(lambda: http_json(status_port, "/health")["ok"])
        feed_srv.settimeout(3.0)
        conn, _ = feed_srv.accept()
        conn.settimeout(2.0)

        t0 = time.time()
        for i in range(20):
            conn.send(record(i, 50.0, 78.5))
            time.sleep(0.05)

        # The POST must fail within the deadline (~8 s) plus backoff, and
        # the status endpoint must remain responsive throughout.
        st = wait_for(lambda: (lambda s: s if s["points"]["failed"] >= 1 else None)(
            http_json(status_port, "/status")), timeout=15)
        elapsed = time.time() - t0
        assert elapsed < 20.0, f"took too long: {elapsed:.1f}s"
        assert st["points"]["failed"] >= 1, st
        assert "tls" in st["last_error"].lower() or "timeout" in st["last_error"].lower(), st

        # Status endpoint still responsive after the bounded failure.
        # Use wait_for: the main loop may be inside another bounded tls_post
        # attempt (up to 8 s) when we first check.
        st2 = wait_for(lambda: http_json(status_port, "/status"), timeout=12)
        assert st2["ok"] is True
        print(f"tls stall bounded failure ok ({elapsed:.1f}s)")
    finally:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
        if conn is not None:
            conn.close()
        feed_srv.close()
        stall_srv.close()
        shutil.rmtree(tmp, ignore_errors=True)


if __name__ == "__main__":
    main()
    spool_recovery_test()
    defaults_test()
    stall_no_duplicates_test()
    stale_sample_fresh_receipt_test()
    nan_inf_fields_test()
    tls_stall_bounded_test()
