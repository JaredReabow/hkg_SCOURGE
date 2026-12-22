#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host-side bench test for battery_daemon on vcan0.

Runs power-telemetryd as the single feed producer (I-CAN 0x2FC/0x326 plus
cached-frame polling) and covers battery_daemon's feed consumption, micom
commands (0x0C7 preheat, 0x4ED nav override, 0x4E8/0x4CC opt-in cluster
display, 0x4A2 charge door), 0x2AD 0x10 active, conditioning-mode
enable/settle, the charge-door gear-gate-disabled path, optimistic feedback,
and the session-bus Home/Star monitor.
"""
import glob
import json
import os
from pathlib import Path
import shutil
import signal
import socket
import struct
import subprocess
import sys
import tempfile
import time
import urllib.request

REPO = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(REPO / "tools" / "battery"))
import decode_curve_log  # noqa: E402

IFACE = "vcan0"
PORT = 18088
PT_PORT = 18198
DAEMON = os.path.join(os.path.dirname(__file__), "..", "src", "battery_daemon")
PT_DAEMON = os.path.join(os.path.dirname(__file__), "..", "..", "power-telemetry",
                         "src", "power-telemetryd")


def can_socket():
    s = socket.socket(socket.AF_CAN, socket.SOCK_RAW, socket.CAN_RAW)
    s.bind((IFACE,))
    s.settimeout(0.2)
    return s


def send(s, can_id, data):
    s.send(struct.pack("=IB3x8s", can_id, len(data), bytes(data)))


def http(path, method="GET", port=PORT):
    req = urllib.request.Request(f"http://127.0.0.1:{port}{path}", method=method)
    with urllib.request.urlopen(req, timeout=2) as r:
        return json.loads(r.read().decode())


def wait_state(want, timeout=5.0):
    end = time.time() + timeout
    while time.time() < end:
        st = http("/status")
        if st["state"] == want:
            return st
        time.sleep(0.05)
    raise AssertionError(f"state {want!r} not reached; last={st}")


def wait_door(want, timeout=6.0):
    end = time.time() + timeout
    while time.time() < end:
        st = http("/status")
        if st["door_message"] == want:
            return st
        time.sleep(0.05)
    raise AssertionError(f"door {want!r} not reached; last={st}")


def read_log(path):
    try:
        with open(path) as f:
            return f.read()
    except FileNotFoundError:
        return ""


def expect_409(path, reason, port=PORT):
    try:
        http(path, "POST", port)
        raise AssertionError(f"{path} should be blocked ({reason})")
    except urllib.error.HTTPError as e:
        body = json.loads(e.read().decode())
        assert body["reason"] == reason, body
        return body


def wait_home_field(field, want, timeout=5.0):
    end = time.time() + timeout
    st = None
    while time.time() < end:
        st = http("/status")
        if st.get(field) == want:
            return st
        time.sleep(0.05)
    raise AssertionError(f"{field} {want!r} not reached; last={st}")


GEAR_PARK = [0, 0, 0, 0, 0x10, 0, 0, 0]
GEAR_DRIVE = [0, 0, 0, 0, 0x05, 0, 0, 0]
CABLE_NONE = [0xE9, 0x03, 0x33, 0x00, 0x00, 0x00, 0x00, 0x00]
CABLE_PLUGGED = [0xE9, 0x03, 0x33, 0x04, 0x10, 0x05, 0x00, 0x00]
CABLE_CHARGING = [0xE9, 0x03, 0x33, 0x14, 0x01, 0x00, 0x72, 0x01]
DOOR_CLOSED = [0xFF, 0x00, 0xD0, 0x00, 0x54, 0, 0, 0]
DOOR_OPEN = [0xFF, 0x00, 0x20, 0x00, 0x52, 0, 0, 0]


def main():
    subprocess.run(["ip", "link", "show", IFACE], check=True,
                   stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    s = can_socket()

    stub_dir = tempfile.mkdtemp(prefix="battery_stub_")
    stub = os.path.join(stub_dir, "CANService")
    dbus_log = os.path.join(stub_dir, "dbus.log")
    dbus_fail = os.path.join(stub_dir, "fail")
    door_fail = os.path.join(stub_dir, "door_fail")
    cache_sleep = os.path.join(stub_dir, "cache_sleep")
    with open(stub, "w") as f:
        f.write("#!/bin/sh\n"
                "printf '%s\\n' \"$*\" >> \"$DBUS_LOG\"\n"
                "case \"$*\" in\n"
                "*AskCANMMCANMicomReq*)\n"
                "  if [ -f \"$DBUS_CACHE_SLEEP\" ]; then sleep 5; fi\n"
                "  ;;\n"
                "*0x04,0xa2*|*0x04,0xc5*)\n"
                "  # Charge-door frames fail only when the regression test\n"
                "  # asks for it, so the dash/burst children keep succeeding.\n"
                "  if [ -f \"$DBUS_DOOR_FAIL\" ]; then exit 1; fi\n"
                "  ;;\n"
                "esac\n"
                "if [ -f \"$DBUS_FAIL\" ]; then exit 1; fi\n"
                "exit 0\n")
    os.chmod(stub, 0o755)
    usb_dir = tempfile.mkdtemp(prefix="battery_usb_")
    stats_dir = tempfile.mkdtemp(prefix="battery_stats_")
    stats_dir2 = tempfile.mkdtemp(prefix="battery_stats2_")
    curve_dir = tempfile.mkdtemp(prefix="battery_curve_")
    env = dict(os.environ, DBUS_LOG=dbus_log, DBUS_FAIL=dbus_fail,
               DBUS_DOOR_FAIL=door_fail, DBUS_CACHE_SLEEP=cache_sleep,
               BATTERY_USB_ROOT=usb_dir)

    # Private session bus standing in for the app-manager bus.  Dbuslaunch.sh
    # writes its address to /tmp/session_appmgr on the head unit; here the
    # daemon reads the same kind of file for its Home/Star monitor.
    bus_dir = tempfile.mkdtemp(prefix="battery_bus_")
    bus_sock = os.path.join(bus_dir, "bus")
    bus_file = os.path.join(bus_dir, "session_appmgr")
    bus = subprocess.Popen(
        ["dbus-daemon", "--session", f"--address=unix:path={bus_sock}",
         "--print-address"],
        stdout=subprocess.PIPE, stderr=subprocess.DEVNULL, text=True)
    bus_addr = bus.stdout.readline().strip()
    assert bus_addr.startswith("unix:"), bus_addr
    with open(bus_file, "w") as f:
        f.write(bus_addr + "\n")
    dbus_send_bin = shutil.which("dbus-send") or "/usr/bin/dbus-send"
    for stale in ("/tmp/last_error_dump", "/tmp/dump_result"):
        try:
            os.unlink(stale)
        except FileNotFoundError:
            pass

    feed_dir = tempfile.mkdtemp(prefix="battery_feed_")
    feed_sock = os.path.join(feed_dir, "feed.sock")

    def pt_http(path, port=PT_PORT):
        with urllib.request.urlopen(
                f"http://127.0.0.1:{port}{path}", timeout=2) as r:
            return json.loads(r.read().decode())

    pt_proc = subprocess.Popen(
        [PT_DAEMON, "--iface", IFACE, "--aux-iface", "",
         "--port", str(PT_PORT), "--socket", feed_sock,
         "--micom-bin", stub, "--sample-ms", "20", "--no-gps"],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
    daemon = None
    try:
        for _ in range(50):
            try:
                pt_http("/health")
                break
            except Exception:
                time.sleep(0.05)
        else:
            raise AssertionError("power-telemetryd did not start")

        daemon = subprocess.Popen(
            [DAEMON, "--feed-socket", feed_sock, "--port", str(PORT),
             "--status-file", "/tmp/battery_status.json",
             "--micom-send", stub,
             "--micom-bin", stub,
             "--temp-hold-ms", "1000",
             "--stats-dir", stats_dir,
             "--curve-dir", curve_dir,
             "--session-bus-file", bus_file],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        for _ in range(50):
            try:
                http("/health")
                break
            except Exception:
                time.sleep(0.05)
        else:
            raise AssertionError("daemon did not start")

        # ---- cached-frame polling -----------------------------------
        # The daemon asks the micom for 0x2AD/0x25D/0x2FC/0x326/0x036
        # because they are not reliably broadcast on can0.
        deadline = time.time() + 3.0
        cache_lines = []
        while time.time() < deadline:
            cache_lines = [l for l in read_log(dbus_log).splitlines()
                           if "AskCANMMCANMicomReq" in l]
            if (any("0x02,0xad" in l for l in cache_lines)
                    and any("0x02,0xfc" in l for l in cache_lines)):
                break
            time.sleep(0.1)
        assert any("0x02,0xad" in l for l in cache_lines), cache_lines
        assert any("0x02,0xfc" in l for l in cache_lines), cache_lines
        print("cached-frame polling ok")

        # ---- live log endpoint + manual USB dump ----------------------
        with open("/tmp/daemon.log", "w") as f:
            f.write("battery test log marker\n")
        with open("/tmp/install.log", "w") as f:
            f.write("install test marker\n")
        st = http("/logs?source=daemon")
        assert st["ok"] is True and "battery test log marker" in st["log"], st
        st = http("/logs?source=install")
        assert st["ok"] is True and "install test marker" in st["log"], st
        # daemon.log is capped at 1 MiB on the 1 s tick: the unit redirects
        # stderr into it, so unbounded growth is what filled /rw_data.
        with open("/tmp/daemon.log", "wb") as f:
            f.write(b"x" * (1536 * 1024))
        deadline = time.time() + 6
        while time.time() < deadline and os.path.getsize("/tmp/daemon.log") > 1024 * 1024:
            time.sleep(0.2)
        assert os.path.getsize("/tmp/daemon.log") <= 1024 * 1024
        r = http("/logs/dump", "POST")
        assert r.get("ok") is True, r
        st = None
        for _ in range(600):
            st = http("/status")
            if st.get("dump_state") in ("ok", "error"):
                break
            time.sleep(0.1)
        assert st and st["dump_state"] == "ok", st
        bundles = sorted(glob.glob(os.path.join(usb_dir, "battery_logs_*")))
        assert bundles, "no log bundle written"
        assert os.path.isfile(os.path.join(bundles[-1], "state.txt"))
        assert os.path.isfile(os.path.join(bundles[-1], "status.json"))
        print("logs endpoint + manual USB dump ok:", bundles[-1])

        # ---- no 0x2AD on this bus: start/stop still send the bursts ----
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x326, CABLE_NONE)
        send(s, 0x036, GEAR_PARK)
        send(s, 0x3AA, DOOR_CLOSED)
        time.sleep(0.1)
        before = read_log(dbus_log)
        r = http("/start", "POST")
        assert r["ok"] is True, r
        time.sleep(0.9)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x00,0xc7,0x08" in l]
        assert len([l for l in new if "0x40,0x03" in l]) >= 3, new
        st = http("/status")
        # WiCAN: without status frames nothing confirms the start, so the
        # daemon keeps "starting" until the started timeout assumes success.
        assert st["state"] == "starting", st
        assert st["ver"], st
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x04,0xe8,0x08" in l]
        assert not new, "automatic cluster countdown should be off by default"
        r = http("/dash/on", "POST")
        assert r["ok"] is True, r
        time.sleep(0.4)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x04,0xe8,0x08" in l]
        assert new, "no cluster display frames after /dash/on"
        http("/dash/off", "POST")
        new = [l for l in log[len(before):].splitlines() if "0x04,0xed,0x08" in l]
        assert new, "no 0x4ED nav override during start"
        assert any("0x10,0xa0,0x00" in l for l in new), new
        print("no-0x2AD start burst + opt-in cluster display ok")
        before = read_log(dbus_log)
        r = http("/stop", "POST")
        assert r["ok"] is True, r
        time.sleep(0.9)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x00,0xc7,0x08" in l]
        assert len([l for l in new if "0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00" in l]) >= 3, new
        st = http("/status")
        assert st["state"] == "idle" and st["message"] == "stopped", st
        print("no-0x2AD start/stop bursts ok")

        # ---- baseline I-CAN frames -----------------------------------
        send(s, 0x038, [0x04, 0, 0, 0, 0xF0, 0x39, 0x96, 0xD4])
        # 0x2FC: bytes 2/3 are min/max temperature (7/8 C), byte7 SoC 0x9D.
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x2AE, [0x01, 0x00, 0xFF, 0x3F, 0x01, 0x01, 0x00, 0x00])
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        time.sleep(0.2)

        st = http("/status")
        assert st["batt_min_c"] == 7, st
        assert st["temp_source"] == "0x2FC b2", st
        assert st["batt_b2"] == 7 and st["batt_b4"] == 0, st
        assert st["temp_byte"] == 2, st
        assert st["batt_raw"] == "0A 00 07 08 00 00 90 9D", st
        assert st["soc_pct"] == 78.5, st
        assert st["soc_valid"] is True, st
        print("baseline ok: 0x2FC b2 7 C, SoC", st["soc_pct"])

        # Out-of-range pack data is rejected, not clamped into an edge cell.
        stats_before = http("/stats")["stats_samples"]
        send(s, 0x2FC, [0x0A, 0, 70, 8, 0, 0, 0x90, 0xFF])
        time.sleep(0.2)
        st = http("/status")
        assert st["batt_valid"] is False, st
        assert st["soc_valid"] is False, st
        assert http("/stats")["stats_samples"] == stats_before, st
        # Issue #24: with the min-cell temperature invalid the 21 C cutoff
        # cannot be evaluated, so Start is refused and no micom TX frame is
        # sent (cache polls from power-telemetryd are not TX frames).
        assert st["ok"] is False and st["blocked_reason"] == "invalid", st
        assert st["telemetry_reason"] == "invalid", st
        before = read_log(dbus_log)
        expect_409("/start", "invalid")
        time.sleep(0.3)
        new = [l for l in read_log(dbus_log)[len(before):].splitlines()
               if "array:byte:" in l and "AskCANMMCANMicomReq" not in l]
        assert not new, ("refused start sent micom frames", new)
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.2)
        print("out-of-range CAN values rejected ok")

        # ---- stats: 0x30E DC power, /env heartbeat, trust, export ----
        send(s, 0x30E, [0x00, 0x00, 0x30, 0x06, 0x21, 0x00, 0x61, 0x06])
        send(s, 0x326, CABLE_CHARGING)
        time.sleep(0.2)
        st = http("/stats")
        assert st["charge_kw"] == 97 and st["charge_kw_valid"] is True, st
        r = http("/env?ambient_c=12.5&heat_w=1800", "POST")
        assert r["ok"] is True, r
        time.sleep(0.2)
        st = http("/status")
        assert st["stats"]["ambient_c"] == 12.5, st
        assert st["stats"]["ambient_valid"] is True, st
        assert st["stats"]["heat_w"] == 1800, st
        assert st["stats"]["heat_w_valid"] is True, st
        st = http("/model")
        assert "charge_curve" in st and st["charge_model_valid"] is False, st
        # Battery-care watts are trusted only while preheating at <=21 C.
        send(s, 0x2FC, [0x0A, 0, 18, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x2AD, [0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        time.sleep(0.2)
        st = http("/status")
        assert st["precond_raw"] == 0x10, st
        assert st["stats"]["heat_trusted"] is True, st
        send(s, 0x2FC, [0x0A, 0, 22, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.2)
        st = http("/status")
        assert st["stats"]["heat_trusted"] is False, st
        r = http("/stats/export", "POST")
        assert r.get("ok") is True, r
        st = None
        for _ in range(100):
            st = http("/status")
            if st.get("stats_export_state") in ("ok", "error"):
                break
            time.sleep(0.05)
        assert st and st["stats_export_state"] == "ok", st
        exports = sorted(glob.glob(os.path.join(usb_dir, "battery_stats_*")))
        assert exports, "no stats export written"
        assert os.path.isfile(os.path.join(exports[-1], "charge_model.tsv"))
        assert os.path.isfile(os.path.join(exports[-1], "README.txt"))
        print("stats 0x30E / env / trust heuristic / export ok")
        # A cached-frame probe killed at its 2 s timeout is counted by the
        # telemetry feed (not as a battery micom send failure or error dump).
        before_timeouts = pt_http("/status")["cache_timeouts"]
        before_fail = http("/status")["send_fail"]
        open(cache_sleep, "w").close()
        deadline = time.time() + 6.0
        while time.time() < deadline:
            if pt_http("/status")["cache_timeouts"] > before_timeouts:
                break
            time.sleep(0.1)
        os.unlink(cache_sleep)
        time.sleep(0.2)
        assert pt_http("/status")["cache_timeouts"] > before_timeouts, pt_http("/status")
        st = http("/status")
        assert st["send_fail"] == before_fail, st
        print("cache-child timeout counted by telemetry, not battery send failure ok")
        send(s, 0x326, CABLE_NONE)
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        time.sleep(0.1)

        # A single 0x2FC frame with b2=0 is held at the last non-zero value.
        send(s, 0x2FC, [0x0A, 0, 0, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.05)
        st = http("/status")
        assert st["batt_min_c"] == 7, st
        assert "held" in st["temp_source"], st
        print("0x2FC transient-zero hold ok")

        # After the hold window a sustained 0 is reported as 0.
        time.sleep(1.2)
        send(s, 0x2FC, [0x0A, 0, 0, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.05)
        st = http("/status")
        assert st["batt_min_c"] == 0, st
        assert st["temp_source"] == "0x2FC b2", st
        print("0x2FC sustained-zero expiry ok")

        # Min temperature at/above 21 C blocks preheat (WiCAN cutoff).
        send(s, 0x2FC, [0x0A, 0, 21, 0, 0, 0, 0x90, 0x9D])
        time.sleep(0.1)
        expect_409("/start", "temp_high")
        send(s, 0x2FC, [0x0A, 0, 25, 0, 0, 0, 0x90, 0x9D])
        time.sleep(0.1)
        expect_409("/start", "temp_high")
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.1)
        r = http("/start", "POST")
        assert r["ok"] is True, r
        http("/stop", "POST")
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        wait_state("idle")
        print("min-temperature 21 C block ok")

        # ---- start via micom 0x0C7 -----------------------------------
        before = read_log(dbus_log)
        r = http("/start", "POST")
        assert r["ok"] is True, r
        time.sleep(0.6)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x00,0xc7,0x08" in l]
        assert len([l for l in new if "0x40,0x03" in l]) >= 3, new
        assert len([l for l in new if "0xe0,0x07" in l]) >= 3, new
        print("start micom burst ok:", new[0])

        send(s, 0x2AD, [0, 0x05, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        st = wait_state("preparing")
        assert st["precond_confirmed"] is True, st
        # This car reports 0x10 while the heater is running; it must count
        # as active/confirmed, not as an unknown state.
        send(s, 0x2AD, [0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        st = wait_state("active")
        assert st["precond_raw"] == 0x10 and st["precond_confirmed"] is True, st
        print("state machine ok: preparing -> active (0x10)")

        # ---- countdown must not run while active --------------------
        before = read_log(dbus_log)
        r = http("/dash/on", "POST")
        assert r["ok"] is True, r
        time.sleep(0.6)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x04,0xe8,0x08" in l]
        assert not new, ("countdown painted while active", new)
        http("/dash/off", "POST")
        print("countdown stops in active ok")

        # ---- stop via micom 0x0C7 ------------------------------------
        before = read_log(dbus_log)
        r = http("/stop", "POST")
        assert r["ok"] is True, r
        time.sleep(0.6)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x00,0xc7,0x08" in l]
        assert len([l for l in new if "0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00" in l]) >= 3, new
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        wait_state("idle")
        time.sleep(0.6)
        mark = len(read_log(dbus_log))
        time.sleep(0.6)
        new = [l for l in read_log(dbus_log)[mark:].splitlines()
               if "0x04,0xed,0x08" in l]
        assert not new, ("0x4ED override continued after stop", new)
        print("stop micom burst ok; 0x4ED stops after /stop")

        # ---- BMS 0x00 means "off": stop must not grind ----------------
        # Regression: raw 0x00 matched no transition, so ST_STOPPING ran
        # four 10 s stop retries (~50 s of "Stopping") before giving up.
        send(s, 0x2AD, [0, 0x00, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        time.sleep(0.1)
        before = read_log(dbus_log)
        r = http("/stop", "POST")
        assert r["ok"] is True, r
        time.sleep(0.9)
        st = http("/status")
        assert st["state"] == "idle", st
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x00,0xc7,0x08" in l]
        assert len([l for l in new if "0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00" in l]) == 3, new
        print("stop with BMS 0x00 (off) exits promptly ok")

        # ---- cluster display is a standalone idle test ----------------
        # The 0x4E8/0x4CC countdown is opt-in and idle-only; it must not
        # paint over the head unit's destination display while heating.
        before = read_log(dbus_log)
        r = http("/dash/on", "POST")
        assert r["ok"] is True and r["dash"] is True, r
        time.sleep(1.2)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines() if "0x04,0xe8,0x08" in l]
        assert len(new) >= 2, new
        http("/dash/off", "POST")
        time.sleep(0.3)
        n2 = len([l for l in read_log(dbus_log)[len(log):].splitlines()
                  if "0x04,0xe8,0x08" in l])
        assert n2 == 0, "display frames kept flowing after dash/off"
        print("cluster display sends without preheat ok")

        # ---- advisory checks must not block --------------------------
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x18])  # 12%
        send(s, 0x2AE, [0x01, 0x00, 0xFF, 0x3F, 0x06, 0x01, 0x00, 0x00])
        time.sleep(0.1)
        r = http("/start", "POST")
        assert r["ok"] is True, r
        http("/stop", "POST")
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        wait_state("idle")
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x2AE, [0x01, 0x00, 0xFF, 0x3F, 0x01, 0x01, 0x00, 0x00])
        print("advisory checks do not block ok")

        # ---- charge door --------------------------------------------
        send(s, 0x036, GEAR_PARK)
        send(s, 0x326, CABLE_NONE)
        send(s, 0x3AA, DOOR_CLOSED)
        time.sleep(0.3)

        st = http("/status")
        assert st["park"] is True and st["gear"] == 0, st
        assert st["cable"] is False and st["cable_known"] is True, st
        assert st["door_state"] == 2 and st["door_known"] is True, st
        print("door baseline ok: Park, cable absent, closed")

        before = read_log(dbus_log)
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True and r["door"] == "opening", r
        time.sleep(0.3)
        log = read_log(dbus_log)
        assert "0x04,0xa2,0x08,0xff,0xff,0xff,0xff,0xff,0xff,0xff,0xff" in log[len(before):], log[-400:]
        assert "0x04,0xa2,0x08,0xff,0xff,0xff,0xdf,0xff,0xff,0xff,0xff" in log[len(before):], log[-400:]
        print("door open micom ok (all-FF + DF, factory frames)")

        send(s, 0x3AA, DOOR_OPEN)
        st = wait_door("open")
        assert st["door_state"] == 1 and st["door_source"] == "can", st
        print("door open CAN feedback ok")

        before = read_log(dbus_log)
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True and r["door"] == "open", r
        time.sleep(0.2)
        before_doors = [l for l in before.splitlines() if "0x04,0xa2,0x08" in l]
        after_doors = [l for l in read_log(dbus_log).splitlines() if "0x04,0xa2,0x08" in l]
        assert after_doors == before_doors, "duplicate open command was sent"
        print("door already-open no-op ok")

        time.sleep(0.6)
        before = read_log(dbus_log)
        r = http("/chargedoor/close?park=1", "POST")
        assert r["ok"] is True and r["door"] == "closing", r
        time.sleep(0.3)
        assert "0x04,0xa2,0x08,0xff,0xff,0xff,0xef,0xff,0xff,0xff,0xff" in read_log(dbus_log)[len(before):]
        send(s, 0x3AA, DOOR_CLOSED)
        st = wait_door("closed")
        assert st["door_state"] == 2 and st["door_source"] == "can", st
        print("door close CAN feedback ok")

        # The 0x036 gear signal is unreliable and no longer gates the door.
        send(s, 0x036, GEAR_DRIVE)
        time.sleep(0.2)
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True and r["door"] == "opening", r
        st = wait_door("open", timeout=4.0)
        assert st["door_source"] == "command", st
        print("door open with gear=Drive ok (gear gate disabled)")

        # Park unknown (stale 0x036) also does not gate it.
        time.sleep(2.5)
        r = http("/chargedoor/close", "POST")
        assert r["ok"] is True and r["door"] == "closing", r
        st = wait_door("closed", timeout=4.0)
        print("door close with gear unknown ok (gear gate disabled)")

        # Cable gate (still enforced when a cable is actually observed).
        send(s, 0x326, CABLE_PLUGGED)
        time.sleep(0.2)
        expect_409("/chargedoor/open?park=1", "cable_plugged")
        send(s, 0x326, CABLE_CHARGING)
        time.sleep(0.2)
        expect_409("/chargedoor/open?park=1", "cable_plugged")
        print("door cable/charging gate ok")

        # Unknown cable (aged out) is advisory and allows the command.
        time.sleep(2.5)
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True and r["door"] == "opening", r
        st = wait_door("open", timeout=4.0)
        assert st["door_source"] == "command", st
        print("door with unknown cable allowed ok")

        # dbus-send failure -> retry once -> send_failed.
        time.sleep(0.6)
        send(s, 0x036, GEAR_PARK)
        send(s, 0x326, CABLE_NONE)
        time.sleep(0.1)
        before_bundles = set(glob.glob(os.path.join(usb_dir, "battery_logs_*")))
        open(dbus_fail, "w").close()
        r = http("/chargedoor/close?park=1", "POST")
        assert r["ok"] is True, r
        st = wait_door("send_failed", timeout=4.0)
        os.unlink(dbus_fail)
        new_bundles = set()
        for _ in range(600):
            new_bundles = set(glob.glob(os.path.join(usb_dir, "battery_logs_*"))) - before_bundles
            if new_bundles:
                break
            time.sleep(0.1)
        assert new_bundles, "failed door send did not trigger a log dump"
        newest = sorted(new_bundles)[-1]
        for _ in range(100):
            if os.path.isfile(os.path.join(newest, "state.txt")):
                break
            time.sleep(0.1)
        with open(os.path.join(newest, "state.txt")) as f:
            assert "reason=charge_door_failed" in f.read()
        print("door send-failed path ok + error dump")

        # ---- a mid-sequence cable plug cancels the next retry ---------
        send(s, 0x326, CABLE_NONE)
        r = http("/chargedoor/close?park=1", "POST")
        assert r["ok"] is True, r
        wait_door("closed", timeout=4.0)
        time.sleep(0.7)
        open(door_fail, "w").close()
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True, r
        time.sleep(0.7)                    # first send failed; retry due
        send(s, 0x326, CABLE_PLUGGED)
        st = wait_door("cable_plugged", timeout=3.0)
        os.unlink(door_fail)
        send(s, 0x326, CABLE_NONE)
        for _ in range(50):
            st = http("/status")
            if st["cable_known"] and not st["cable"]:
                break
            time.sleep(0.05)
        assert st["door_busy"] is False, st
        time.sleep(0.6)                    # past the door-command cooldown
        r = http("/chargedoor/open", "POST")
        assert r["ok"] is True, r
        wait_door("open", timeout=4.0)
        print("door retry re-checks cable veto ok")

        # ---- unknown cable state no longer blocks the door ------------
        # Regression: 0x326 is invisible on the car, so "cable_unknown"
        # permanently disabled the charge door.  An observed cable still
        # vetoes; an unknown one is advisory only.
        send(s, 0x036, GEAR_PARK)
        time.sleep(2.5)                    # age out the cable/door frames
        r = http("/chargedoor/close?park=1", "POST")
        assert r["ok"] is True and r["door"] == "closing", r
        st = wait_door("closed", timeout=4.0)
        assert st["door_source"] == "command", st
        r = http("/chargedoor/open?park=1", "POST")
        assert r["ok"] is True and r["door"] == "opening", r
        st = wait_door("open", timeout=4.0)
        assert st["door_source"] == "command", st
        print("door close+open with unknown cable allowed ok")

        # ---- door send failure must not be masked by dash frames ------
        # Regression: the door feedback used to read a child-exit status
        # shared with the dash/burst sends.  With the dash overlay active
        # (a fork every 500 ms exiting 0), a failing door command was
        # masked as a success within 1.2 s and the door was reported
        # "closed (commanded)".  The door now tracks its own child.
        send(s, 0x036, GEAR_PARK)
        send(s, 0x326, CABLE_NONE)
        time.sleep(0.1)
        r = http("/dash/on", "POST")
        assert r["ok"] is True, r
        time.sleep(0.8)                    # dash children now exiting 0
        time.sleep(0.6)                    # past the door cooldown
        before_limited = set(glob.glob(os.path.join(usb_dir, "battery_logs_*")))
        open(door_fail, "w").close()
        r = http("/chargedoor/close?park=1", "POST")
        assert r["ok"] is True, r
        st = wait_door("send_failed", timeout=6.0)
        assert st["door_state_name"] != "closed" or st["door_source"] != "command", st
        os.unlink(door_fail)
        http("/dash/off", "POST")
        time.sleep(1.0)
        assert set(glob.glob(os.path.join(usb_dir, "battery_logs_*"))) == before_limited, \
            "error dump was not rate-limited"
        print("door send-fail not masked by dash frames ok + rate limit")

        # ---- session-bus Home/Star monitor ---------------------------
        st = wait_home_field("home_monitor", True)
        assert st["home_seq"] == 0 and st["home_source"] == "none", st
        assert st["last_app_key"] == -1, st

        # Star/custom key: signal custom_key_value(int) on
        # com.lge.avn.appmanager.info.
        subprocess.run(
            [dbus_send_bin, f"--address={bus_addr}", "--type=signal",
             "/test", "com.lge.avn.appmanager.info.custom_key_value",
             "int32:7"], check=True)
        st = wait_home_field("home_seq", 1)
        assert st["home_source"] == "star", st
        assert st["last_app_key"] == 7, st
        print("star custom_key_value ok: seq 1, key 7")

        # Home request: method call NotifyRequestHomeScreen on
        # com.lge.hkmc.avn.appfunc.appInterface.  dbus-send reports
        # ServiceUnknown because nothing owns the destination name; the
        # monitor still observes the method call.
        subprocess.run(
            [dbus_send_bin, f"--address={bus_addr}", "--type=method_call",
             "--dest=com.test", "/test",
             "com.lge.hkmc.avn.appfunc.appInterface.NotifyRequestHomeScreen",
             "array:byte:0x01"],
            stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, check=False)
        st = wait_home_field("home_seq", 2)
        assert st["home_source"] == "home", st
        print("home NotifyRequestHomeScreen ok: seq 2")

        # ---- WiCAN sequence on a fast-timing daemon --------------------
        # Second instance with short retry/timeout pacing.  It opens its own
        # socket, so it only sees frames sent from now on.
        PORT2 = 18189
        def http2(path, method="GET"):
            req = urllib.request.Request(
                f"http://127.0.0.1:{PORT2}{path}", method=method)
            with urllib.request.urlopen(req, timeout=2) as r:
                return json.loads(r.read().decode())

        def wait_state2(want, timeout=6.0):
            end = time.time() + timeout
            st = None
            while time.time() < end:
                st = http2("/status")
                if st["state"] == want:
                    return st
                time.sleep(0.05)
            raise AssertionError(f"daemon2 state {want!r} not reached; last={st}")

        proc2 = subprocess.Popen(
            [DAEMON, "--feed-socket", feed_sock, "--port", str(PORT2),
             "--status-file", "/tmp/battery_status2.json",
             "--stats-dir", stats_dir2, "--curve-dir", curve_dir,
             "--micom-send", stub, "--no-session-monitor",
             "--retry-ms", "300", "--started-timeout-ms", "1500"],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True, env=env)
        try:
            for _ in range(40):
                try:
                    http2("/health"); break
                except Exception:
                    time.sleep(0.05)
            else:
                raise AssertionError("fast daemon did not start")

            # Issue #24: Start now requires fresh required telemetry (a
            # valid min-cell temperature), so send a 0x2FC for this daemon
            # before the start below.
            send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
            time.sleep(0.3)

            # No status frames: one burst, then report an UNCONFIRMED
            # request after the started timeout. Never claim heating
            # without evidence.
            before = read_log(dbus_log)
            r = http2("/start", "POST")
            assert r["ok"] is True, r
            # The burst is paced by the 50 ms poll loop (6 frames) and each
            # frame's stub child needs time to fork/exec/append: wait for the
            # burst lines instead of reading the log at a fixed offset.
            deadline = time.time() + 4.0
            burst_lines = []
            while time.time() < deadline:
                burst_lines = [l for l in read_log(dbus_log)[len(before):].splitlines()
                               if "0x00,0xc7,0x08" in l]
                if (len([l for l in burst_lines if "0x40,0x03" in l]) >= 3
                        and len([l for l in burst_lines if "0xe0,0x07" in l]) >= 3):
                    break
                time.sleep(0.1)
            assert len([l for l in burst_lines if "0x40,0x03" in l]) == 3, burst_lines
            assert len([l for l in burst_lines if "0xe0,0x07" in l]) == 3, burst_lines
            # start display is opt-in: enable it for this assertion
            http2("/dash/on", "POST")
            # start display: no status -> unit M, flag BLUE_4, countdown 1 s
            deadline = time.time() + 3.0
            disp = []
            while time.time() < deadline:
                disp = [l for l in read_log(dbus_log)[len(before):].splitlines()
                        if "0x04,0xe8,0x08" in l]
                if disp:
                    break
                time.sleep(0.1)
            assert disp and "0x00,0x00,0x00,0x00,0x01,0x00,0x04,0x00" in disp[0], disp
            st = wait_state2("timeout", timeout=4.0)
            assert st["message"] == "requested_unconfirmed", st
            assert st["precond_confirmed"] is False, st
            print("no-status start reports unconfirmed, not active")

            # A sustained idle report ends the unconfirmed request without
            # /stop; a single transient frame must not (2 s debounce).
            send(s, 0x2AD, [0, 0x00, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
            time.sleep(2.3)
            st = wait_state2("idle", timeout=3.0)
            assert st["message"] == "idle", st
            print("unconfirmed request ends on sustained idle ok")

            # A late BMS start after that idle is still followed.
            send(s, 0x2AD, [0, 0x05, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
            st = wait_state2("preparing", timeout=3.0)
            assert st["precond_confirmed"] is True, st
            print("late BMS start after timeout recovery ok")

            # Status appears (BMS off): start retries 4x, then the WiCAN
            # cleanup stop burst (one shot, no stop retries) -> "stopped".
            send(s, 0x2AD, [0, 0x00, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
            time.sleep(0.1)
            http2("/stop", "POST")
            wait_state2("idle", timeout=4.0)
            # Issue #24: refresh the required telemetry before this start.
            send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
            time.sleep(0.3)
            before = read_log(dbus_log)
            r = http2("/start", "POST")
            assert r["ok"] is True, r
            st = wait_state2("idle", timeout=8.0)
            assert st["message"] == "stopped", st
            deadline = time.time() + 4.0
            new = []
            while time.time() < deadline:
                new = [l for l in read_log(dbus_log)[len(before):].splitlines()
                       if "0x00,0xc7,0x08" in l]
                # 5 start bursts (initial + 4 retries) then one cleanup stop burst
                if (len([l for l in new if "0x40,0x03" in l]) >= 15
                        and len([l for l in new
                                 if "0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00" in l]) >= 3):
                    break
                time.sleep(0.1)
            assert len([l for l in new if "0x40,0x03" in l]) == 15, new
            assert len([l for l in new if "0x00,0x00,0x00,0x00,0x00,0x00,0x00,0x00" in l]) == 3, new
            print("start retries exhausted -> cleanup stop burst ok")
        finally:
            proc2.terminate()
            try:
                proc2.wait(timeout=3)
            except subprocess.TimeoutExpired:
                proc2.kill()

        # ---- SMACK self-report --------------------------------------
        st = http("/status")
        assert st.get("smack"), st
        assert "smack_expected" in st and "smack_ok" in st, st
        assert st["smack_ok"] is True, st
        assert st.get("smack_send") and st.get("smack_monitor"), st
        print("smack self-report ok:", st["smack"],
              "send:", st["smack_send"], "monitor:", st["smack_monitor"])

        # ---- 0x25D EV_BatteryConditioning + gear raw ----------------
        send(s, 0x25D, [0, 0, 0x11, 0, 0, 0x40, 0, 0])   # data[5]=0x40 -> cond 1
        time.sleep(0.1)
        st = http("/status")
        assert st["batt_cond"] == 1 and st["batt_cond_known"] is True, st
        send(s, 0x25D, [0, 0, 0x11, 0, 0, 0x80, 0, 0])   # data[5]=0x80 -> cond 2
        time.sleep(0.1)
        st = http("/status")
        assert st["batt_cond"] == 2, st
        send(s, 0x036, [0x11, 0x22, 0x33, 0x05, 0x50, 0, 0, 0])  # b3=5&3=1, b4=0x50&0xF=0
        time.sleep(0.1)
        st = http("/status")
        assert st["gear_b3"] == 1 and st["gear_b4"] == 0, st
        assert st["gear_raw"] == "11 22 33 05 50 00 00 00", st
        print("0x25D batt_cond + 0x036 raw gear decodes ok")

        # ---- compact preheat/charge curve logs + status write rate ---
        send(s, 0x2FC, [0x0A, 0, 10, 8, 0, 0, 0x90, 0x78])  # 10 C, 60% SoC
        send(s, 0x326, CABLE_NONE)
        send(s, 0x2AD, [0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        r = http("/env?ambient_c=15&heat_w=1800", "POST")
        assert r["ok"] is True, r
        time.sleep(0.5)
        # Issue #24 bench hygiene: Start now requires fresh telemetry, so the
        # 0x2FC inserts for the fast-timing second instance (proc2) keep the
        # temperature valid during proc2's section too.  proc2 shares this
        # curve dir and leaves finalized session files behind, and the main
        # daemon's current session may be one that started during proc2's
        # section — so name order no longer identifies the file under test.
        # Pick the session file actually being written (no footer yet).
        preheat_path = None
        deadline = time.time() + 3.0
        while time.time() < deadline:
            for cand in reversed(sorted(glob.glob(
                    os.path.join(curve_dir, "preheat", "*.sbc")))):
                try:
                    if not decode_curve_log.decode_file(Path(cand))["complete"]:
                        preheat_path = Path(cand)
                        break
                except Exception:
                    continue
            if preheat_path is not None:
                break
            time.sleep(0.1)
        assert preheat_path is not None, "no active preheat curve file"
        size_first = preheat_path.stat().st_size
        time.sleep(1.5)
        assert preheat_path.stat().st_size == size_first, \
            "unchanged preheat hold wrote bytes"
        # The on-disk status mirror is no longer rewritten at 1 Hz. Keep the
        # CAN frames fresh so no legitimate freshness transition occurs.
        send(s, 0x2FC, [0x0A, 0, 10, 8, 0, 0, 0x90, 0x78])
        send(s, 0x326, CABLE_NONE)
        send(s, 0x2AD, [0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        send(s, 0x3AA, DOOR_CLOSED)
        send(s, 0x036, GEAR_PARK)
        time.sleep(0.5)
        st1 = os.stat("/tmp/battery_status.json")
        for _ in range(5):
            send(s, 0x2FC, [0x0A, 0, 10, 8, 0, 0, 0x90, 0x78])
            send(s, 0x326, CABLE_NONE)
            send(s, 0x2AD, [0, 0x10, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
            send(s, 0x3AA, DOOR_CLOSED)
            send(s, 0x036, GEAR_PARK)
            time.sleep(0.45)
        st2 = os.stat("/tmp/battery_status.json")
        assert st1.st_ino == st2.st_ino and st1.st_mtime_ns == st2.st_mtime_ns, \
            "status.json was rewritten while state was stable"
        time.sleep(4.0)
        assert preheat_path.stat().st_size == size_first, \
            "5 s sample with unchanged values wrote bytes"
        send(s, 0x2FC, [0x0A, 0, 11, 8, 0, 0, 0x90, 0x78])
        time.sleep(5.4)
        send(s, 0x2FC, [0x0A, 0, 12, 8, 0, 0, 0x90, 0x78])
        time.sleep(5.4)
        model = http("/model")
        assert model["preheat_curve"]["active"] is True, model
        assert model["preheat_curve"]["available"] is True, model
        assert len(model["preheat_curve"]["points"]) >= 2, model
        recent = [row[1] for row in model["preheat_curve"]["points"][-4:]]
        assert 10 in recent and 11 in recent and 12 in recent, recent
        # Finish by crossing the target temperature (preheat_end_session).
        send(s, 0x2FC, [0x0A, 0, 22, 8, 0, 0, 0x90, 0x78])
        time.sleep(0.6)
        model = http("/model")
        assert model["preheat_curve"]["active"] is False, model
        assert model["preheat_curve"]["complete"] is True, model
        assert model["preheat_curve"]["available"] is True, model
        doc = decode_curve_log.decode_file(preheat_path)
        assert doc["kind"] == "preheat", doc
        assert doc["complete"] is True, doc
        assert len(doc["samples"]) >= 3, doc
        temps = [row["temp_c"] for row in doc["samples"]]
        assert 10 in temps and 11 in temps and 12 in temps, temps
        raw = preheat_path.read_bytes()
        for cut in (33, 36, 40, len(raw) // 2, len(raw) - 3, len(raw) - 1):
            torn = decode_curve_log.decode_bytes(raw[:cut])
            assert torn["kind"] == "preheat" and torn["complete"] is False, cut
        print("preheat curve log + change-only writes + decode ok")

        # Charge session live curve (existing 0x30E kW, no new bus reads).
        send(s, 0x2FC, [0x0A, 0, 25, 8, 0, 0, 0x90, 0x78])
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        send(s, 0x30E, [0, 0, 0, 0, 0, 0, 100, 0])
        send(s, 0x326, CABLE_CHARGING)
        time.sleep(5.4)
        send(s, 0x30E, [0, 0, 0, 0, 0, 0, 90, 0])
        r = http("/env?ambient_c=15&heat_w=0", "POST")
        assert r["ok"] is True, r
        time.sleep(5.4)
        model = http("/model")
        live = model["charge_live_curve"]
        assert live["active"] is True, live
        assert live["available"] is True, live
        assert len(live["points"]) >= 2, live
        assert live["peak_kw"] >= 100.0, live
        assert live["energy_wh"] > 0, live
        charge_files = sorted(glob.glob(os.path.join(curve_dir, "charge", "*.sbc")))
        assert charge_files, "no charge curve file created"
        cdoc = decode_curve_log.decode_file(Path(charge_files[-1]))
        assert cdoc["kind"] == "charge" and cdoc["samples"], cdoc
        print("charge live curve log + summary ok")
        time.sleep(0.2)
        send(s, 0x30E, [0, 0, 0, 0, 0, 0, 0, 0])
        send(s, 0x326, CABLE_NONE)
        send(s, 0x2AD, [0, 0x01, 0, 0x40, 0xFF, 0xFF, 0xFF, 0x0F])
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        time.sleep(0.2)

        # ---- conditioning-mode enable + settle ---------------------
        http("/stop", "POST")
        wait_state("idle", timeout=8)
        send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
        send(s, 0x25D, [0, 0, 0x11, 0, 0, 0x40, 0, 0])
        time.sleep(0.1)
        before = read_log(dbus_log)
        r = http("/start", "POST")
        assert r["ok"] is True, r
        time.sleep(0.7)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines()
               if "0x00,0xc7,0x08" in l]
        assert any("0xf0,0x07" in l for l in new), new
        send(s, 0x25D, [0, 0, 0x11, 0, 0, 0x80, 0, 0])
        time.sleep(3.4)
        log = read_log(dbus_log)
        new = [l for l in log[len(before):].splitlines()
               if "0x00,0xc7,0x08" in l]
        assert any("0x40,0x03" in l for l in new), new
        http("/stop", "POST")
        send(s, 0x2AD, [0, 0x00, 0, 0, 0, 0, 0, 0])
        wait_state("idle", timeout=8)
        print("conditioning-mode enable + settle ok")

        # ---- power-telemetry snapshot -------------------------------
        snap = None
        for _ in range(40):
            snap = pt_http("/snapshot")
            if abs(snap.get("soc_pct", 0) - 78.5) < 0.01:
                break
            time.sleep(0.05)
        assert abs(snap["soc_pct"] - 78.5) < 0.01, snap
        assert snap["valid"] != 0, snap
        print("power-telemetry snapshot ok")

        # ---- required-telemetry freshness gating (issue #24) ---------
        # A dedicated daemon + producer pair on their own socket and ports
        # so the main suite above is untouched.  --feed-stale-ms shortens
        # the SPEC 30 s feed bound so the stale case runs fast.
        PORT3 = 18190
        PT_PORT3 = 18199
        feed_dir3 = tempfile.mkdtemp(prefix="battery_feed3_")
        feed_sock3 = os.path.join(feed_dir3, "feed.sock")
        stats_dir3 = tempfile.mkdtemp(prefix="battery_stats3_")
        curve_dir3 = tempfile.mkdtemp(prefix="battery_curve3_")

        def http3(path, method="GET"):
            return http(path, method, PORT3)

        def wait3(field, want, timeout=6.0):
            end = time.time() + timeout
            st = None
            while time.time() < end:
                st = http3("/status")
                if st.get(field) == want:
                    return st
                time.sleep(0.05)
            raise AssertionError(f"daemon3 {field} {want!r} not reached; last={st}")

        def no_micom_tx(before, what):
            # Transmit frames log "array:byte:..."; power-telemetryd's cache
            # polls match too, so exclude AskCANMMCANMicomReq lines.
            new = [l for l in read_log(dbus_log)[len(before):].splitlines()
                   if "array:byte:" in l and "AskCANMMCANMicomReq" not in l]
            assert not new, (what, new)

        daemon3 = None
        pt3 = None
        try:
            # feed_missing: daemon up with no producer on the socket.
            daemon3 = subprocess.Popen(
                [DAEMON, "--feed-socket", feed_sock3, "--port", str(PORT3),
                 "--status-file", "/tmp/battery_status3.json",
                 "--stats-dir", stats_dir3, "--curve-dir", curve_dir3,
                 "--micom-send", stub, "--micom-bin", stub,
                 "--no-session-monitor", "--feed-stale-ms", "1500"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
            for _ in range(50):
                try:
                    http3("/health")
                    break
                except Exception:
                    time.sleep(0.05)
            else:
                raise AssertionError("daemon3 did not start")
            st = http3("/status")
            assert st["ok"] is False, st
            assert st["blocked_reason"] == "feed_missing", st
            assert st["telemetry_reason"] == "feed_missing", st
            before = read_log(dbus_log)
            expect_409("/start", "feed_missing", PORT3)
            time.sleep(0.4)
            no_micom_tx(before, "feed_missing start sent micom frames")
            print("feed_missing refuses start with zero micom TX ok")

            # The producer appears: the feed recovers and a healthy feed
            # starts unchanged.
            pt3 = subprocess.Popen(
                [PT_DAEMON, "--iface", IFACE, "--aux-iface", "",
                 "--port", str(PT_PORT3), "--socket", feed_sock3,
                 "--micom-bin", stub, "--sample-ms", "20", "--no-gps"],
                stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL, env=env)
            for _ in range(50):
                try:
                    pt_http("/health", PT_PORT3)
                    break
                except Exception:
                    time.sleep(0.05)
            else:
                raise AssertionError("power-telemetryd3 did not start")
            send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
            st = wait3("ok", True)
            assert st["blocked_reason"] == "" and st["telemetry_reason"] == "", st
            before = read_log(dbus_log)
            r = http3("/start", "POST")
            assert r["ok"] is True, r
            time.sleep(0.6)
            new = [l for l in read_log(dbus_log)[len(before):].splitlines()
                   if "0x00,0xc7,0x08" in l]
            assert len([l for l in new if "0x40,0x03" in l]) >= 3, new
            http3("/stop", "POST")
            wait3("state", "idle", timeout=5.0)
            print("feed recovery: healthy feed starts unchanged ok")

            # feed_stale: SIGSTOP keeps the socket open but stops records;
            # past --feed-stale-ms the daemon must refuse Start.
            os.kill(pt3.pid, signal.SIGSTOP)
            st = wait3("blocked_reason", "feed_stale")
            assert st["ok"] is False and st["telemetry_reason"] == "feed_stale", st
            before = read_log(dbus_log)
            expect_409("/start", "feed_stale", PORT3)
            time.sleep(0.4)
            no_micom_tx(before, "feed_stale start sent micom frames")
            os.kill(pt3.pid, signal.SIGCONT)
            st = wait3("ok", True)
            assert st["blocked_reason"] == "", st
            r = http3("/start", "POST")
            assert r["ok"] is True, r
            http3("/stop", "POST")
            wait3("state", "idle", timeout=5.0)
            print("feed_stale refuses start; SIGCONT recovery starts ok")

            # invalid: records flow but the min-cell temperature is out of
            # range, so the 21 C cutoff cannot be evaluated.
            send(s, 0x2FC, [0x0A, 0, 70, 8, 0, 0, 0x90, 0xFF])
            st = wait3("blocked_reason", "invalid")
            assert st["ok"] is False and st["telemetry_reason"] == "invalid", st
            before = read_log(dbus_log)
            expect_409("/start", "invalid", PORT3)
            time.sleep(0.4)
            no_micom_tx(before, "invalid start sent micom frames")
            send(s, 0x2FC, [0x0A, 0, 7, 8, 0, 0, 0x90, 0x9D])
            wait3("ok", True)
            print("invalid telemetry refuses start; valid frame recovers ok")
        finally:
            if pt3 is not None:
                try:
                    os.kill(pt3.pid, signal.SIGCONT)
                except ProcessLookupError:
                    pass
                pt3.terminate()
                try:
                    pt3.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    pt3.kill()
            if daemon3 is not None:
                daemon3.terminate()
                try:
                    daemon3.wait(timeout=3)
                except subprocess.TimeoutExpired:
                    daemon3.kill()
            shutil.rmtree(feed_dir3, ignore_errors=True)
            shutil.rmtree(stats_dir3, ignore_errors=True)
            shutil.rmtree(curve_dir3, ignore_errors=True)

        print("ALL TESTS PASSED")
        return 0
    finally:
        if daemon is not None:
            daemon.terminate()
            try:
                daemon.wait(timeout=3)
            except subprocess.TimeoutExpired:
                daemon.kill()
            out, err = daemon.communicate()
            if err.strip():
                print("daemon stderr:", err.strip(), file=sys.stderr)
        pt_proc.terminate()
        try:
            pt_proc.wait(timeout=3)
        except subprocess.TimeoutExpired:
            pt_proc.kill()
        bus.terminate()
        bus.wait(timeout=3)
        shutil.rmtree(stub_dir, ignore_errors=True)
        shutil.rmtree(bus_dir, ignore_errors=True)
        shutil.rmtree(feed_dir, ignore_errors=True)
        shutil.rmtree(curve_dir, ignore_errors=True)
        shutil.rmtree(stats_dir2, ignore_errors=True)


if __name__ == "__main__":
    sys.exit(main())
