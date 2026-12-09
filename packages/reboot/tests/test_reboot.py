#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Daemon tests: CSRF, Origin, clean command, WDT fallback, update interlock."""
from __future__ import annotations

import json
import os
import shutil
import socket
import subprocess
import sys
import tempfile
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = ROOT / "src" / "reboot_daemon"
TMP = Path(tempfile.mkdtemp(prefix="reboot-daemon-test."))
procs: list[subprocess.Popen] = []


def cleanup() -> None:
    for proc in procs:
        if proc.poll() is None:
            proc.kill()
            proc.wait()
    shutil.rmtree(TMP, ignore_errors=True)


def free_port() -> int:
    sock = socket.socket()
    sock.bind(("127.0.0.1", 0))
    port = sock.getsockname()[1]
    sock.close()
    return port


def script(name: str, log: str, stdout: str = "", stderr: str = "",
           code: int = 0) -> Path:
    lines = ["#!/bin/sh", f'echo "$@" >> {log}']
    if stdout:
        lines.append(f'echo "{stdout}"')
    if stderr:
        lines.append(f'echo "{stderr}" >&2')
    lines.append(f"exit {code}")
    path = TMP / name
    path.write_text("\n".join(lines) + "\n")
    path.chmod(0o755)
    return path


def wdt_output() -> Path:
    return TMP / "rw" / "wdt_call.out"


def start(port: int, reboot_cmd: Path, wdt_cmd: Path, wdt_ms: int) -> subprocess.Popen:
    proc = subprocess.Popen(
        [str(BIN), "--rw-dir", str(TMP / "rw"), "--port", str(port),
         "--reboot-command", str(reboot_cmd), "--wdt-command", str(wdt_cmd),
         "--reboot-wdt-ms", str(wdt_ms)],
        stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
    )
    procs.append(proc)
    for _ in range(40):
        if proc.poll() is not None:
            raise AssertionError(f"daemon exited {proc.returncode}")
        try:
            with urllib.request.urlopen(f"http://127.0.0.1:{port}/health", timeout=1) as r:
                if json.load(r).get("service") == "reboot":
                    return proc
        except (OSError, ValueError):
            pass
        time.sleep(0.1)
    raise AssertionError("daemon did not start")


def status(port: int) -> dict:
    with urllib.request.urlopen(f"http://127.0.0.1:{port}/status", timeout=3) as r:
        return json.load(r)


def post(port: int, headers: dict[str, str] | None = None) -> int:
    req = urllib.request.Request(f"http://127.0.0.1:{port}/reboot",
                                 method="POST", headers=headers or {})
    try:
        with urllib.request.urlopen(req, timeout=3) as r:
            return r.status
    except urllib.error.HTTPError as e:
        return e.code


def wait_sent(port: int, timeout: float = 6.0) -> dict:
    deadline = time.time() + timeout
    while time.time() < deadline:
        d = status(port)
        if d["wdt_sent"]:
            return d
        time.sleep(0.1)
    raise AssertionError(f"watchdog never fired: {status(port)}")


def main() -> int:
    try:
        reboot_log = TMP / "reboot.log"
        wdt_log = TMP / "wdt.log"
        reboot_cmd = script("systemctl", reboot_log)
        wdt_cmd = script("wdt", wdt_log, stdout="wdt-stdout",
                         stderr="wdt-stderr")

        # A pre-existing wdt_call.out keeps its mode across open(O_CREAT):
        # the daemon must tighten it to 0600 and truncate the old content.
        (TMP / "rw").mkdir(parents=True, exist_ok=True)
        stale = wdt_output()
        stale.write_text("stale-diagnostic\n")
        stale.chmod(0o644)

        # --- clean path + WDT fallback -------------------------------------
        port = free_port()
        start(port, reboot_cmd, wdt_cmd, 1200)
        d = status(port)
        assert d["state"] == "idle" and d["wdt_sent"] == 0, d

        assert post(port) == 403
        assert post(port, {"X-Reboot-App": "10"}) == 403
        assert post(port, {"X-Reboot-App": "1x"}) == 403
        assert post(port, {"X-Reboot-App": "1", "Origin": "file://"}) == 403
        assert post(port, {"X-Reboot-App": "1", "Origin": "null"}) == 403
        assert post(port, {"X-Reboot-App": "1"}) == 202
        assert post(port, {"X-Reboot-App": "1"}) == 409

        deadline = time.time() + 3
        while not reboot_log.exists() and time.time() < deadline:
            time.sleep(0.05)
        assert reboot_log.read_text().strip() == "reboot --no-block"
        d = wait_sent(port)
        assert d["state"] == "error" and d["wdt_sent"] == 1 and d["wdt_ok"] == 1, d
        assert wdt_log.exists() and wdt_log.read_text().count("\n") == 1
        output = wdt_output().read_text()
        assert "wdt-stdout" in output and "wdt-stderr" in output, output
        mode = stale.stat().st_mode & 0o777
        assert mode == 0o600, f"wdt_call.out mode is {mode:04o}, expected 0600"
        assert "stale-diagnostic" not in output, "wdt_call.out was not truncated"

        procs[0].kill()
        procs[0].wait()

        # --- failed clean command still reaches the watchdog ---------------
        port = free_port()
        fail_cmd = TMP / "failing"
        fail_cmd.write_text("#!/bin/sh\nexit 7\n")
        fail_cmd.chmod(0o755)
        wdt_cmd3 = script("wdt3", TMP / "wdt3.log", stdout="wdt3-out",
                          stderr="wdt3-err", code=5)
        start(port, fail_cmd, wdt_cmd3, 1000)
        assert post(port, {"X-Reboot-App": "1"}) == 202
        d = wait_sent(port)
        assert d["state"] == "error" and d["wdt_sent"] == 1, d
        assert "exited 7" in d["error"], d
        assert d["wdt_ok"] == 0, d
        assert (TMP / "wdt3.log").exists()
        output = wdt_output().read_text()
        assert "wdt3-out" in output and "wdt3-err" in output, output
        procs[-1].kill()
        procs[-1].wait()

        # --- exact comm match: a prefixed updater name is not the OEM one ---
        # /proc/<pid>/comm is the executable basename truncated to 15 bytes.
        # A prefix match would treat "AppUpgrade-helper" as the OEM updater and
        # withhold the hard reset, so a stray copy could poison a run.
        port = free_port()
        sleep_cmd = TMP / "sleepy"
        sleep_cmd.write_text("#!/bin/sh\n/bin/sleep 30\n")
        sleep_cmd.chmod(0o755)
        (TMP / "wdt4.log").unlink(missing_ok=True)
        wdt_output().unlink(missing_ok=True)
        wdt_cmd4 = script("wdt4", TMP / "wdt4.log")
        start(port, sleep_cmd, wdt_cmd4, 1200)
        decoy = TMP / "AppUpgrade-helper"
        shutil.copy(shutil.which("sleep") or "/bin/sleep", decoy)
        decoy_proc = subprocess.Popen([str(decoy), "30"])
        procs.append(decoy_proc)
        assert post(port, {"X-Reboot-App": "1"}) == 202
        d = wait_sent(port)
        assert d["state"] == "error" and d["wdt_sent"] == 1 and d["wdt_ok"] == 1, d
        assert (TMP / "wdt4.log").exists(), "watchdog withheld by a prefixed decoy"
        decoy_proc.kill()
        decoy_proc.wait()
        procs[-2].kill()
        procs[-2].wait()

        # --- update interlock: POST guard and WDT withholding --------------
        port = free_port()
        (TMP / "wdt2.log").unlink(missing_ok=True)
        wdt_output().unlink(missing_ok=True)
        wdt_cmd2 = script("wdt2", TMP / "wdt2.log")
        start(port, sleep_cmd, wdt_cmd2, 1500)

        assert post(port, {"X-Reboot-App": "1"}) == 202
        fake = TMP / "AppUpgrade"
        shutil.copy(shutil.which("sleep") or "/bin/sleep", fake)
        updater = subprocess.Popen([str(fake), "30"])
        procs.append(updater)

        d = wait_sent(port)
        assert d["state"] == "error" and d["wdt_sent"] == 1, d
        assert d["wdt_ok"] == -1, d
        assert "update" in d["message"].lower() or "update" in d["error"].lower(), d
        assert not (TMP / "wdt2.log").exists(), "hard reset sent during an update"
        assert not wdt_output().exists(), "watchdog output written during an update"
        procs[-2].kill()
        procs[-2].wait()

        # POST guard with an update running and the daemon idle.
        port = free_port()
        start(port, sleep_cmd, wdt_cmd2, 1500)
        req = urllib.request.Request(f"http://127.0.0.1:{port}/reboot",
                                     method="POST", headers={"X-Reboot-App": "1"})
        try:
            urllib.request.urlopen(req, timeout=3)
        except urllib.error.HTTPError as e:
            assert e.code == 409, e.code
            body = json.load(e)
            assert body["reason"] == "update_in_progress", body
        else:
            raise AssertionError("reboot accepted while an update was running")

        print("PASS: reboot daemon CSRF/Origin/clean/WDT/update interlock")
        return 0
    finally:
        cleanup()


if __name__ == "__main__":
    raise SystemExit(main())
