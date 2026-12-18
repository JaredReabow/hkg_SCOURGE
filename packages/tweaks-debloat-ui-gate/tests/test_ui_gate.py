#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Host tests for debloat-ui-gate wrapper, unit, drop-ins and manifest."""
from __future__ import annotations

import hashlib
import json
import os
import shlex
import subprocess
import tempfile
import threading
import time
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
WRAPPER = ROOT / "bin" / "ui-ready-gate.sh"
UNIT = ROOT / "systemd" / "fastboot-ui-ready.service"
DROPIN_DIR = ROOT / "systemd" / "dropins"
MANIFEST = ROOT / "manifest.json"
BUILD_MANIFEST = ROOT / "scripts" / "build_manifest.py"
TMP_ROOT = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

GATED = {
    "busybox-syslog.service", "busybox-klogd.service",
    "MediaBrowser.service",
}
EXCLUDED = {
    "sinon.service", "watchdogd.service", "usb-automount.service",
    "connman.service", "iptables-manager.service", "carplay_iAP2.service",
    "carplay_mdnsd.service", "CryptoService.service", "auditd.service",
    "dlt-system.service", "mof.service", "remote.service",
    "mediamanager.service", "credman.service", "vbtd.service", "nua.service",
}


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def parse_dropin(path: Path) -> dict[str, list[tuple[str, str]]]:
    sections: dict[str, list[tuple[str, str]]] = {}
    current = None
    for raw in path.read_text().splitlines():
        line = raw.strip()
        if not line or line.startswith(("#", ";")):
            continue
        if line.startswith("[") and line.endswith("]"):
            current = line[1:-1]
            sections.setdefault(current, [])
            continue
        if current is None or "=" not in line:
            raise AssertionError(f"bad drop-in line in {path}: {raw!r}")
        key, value = line.split("=", 1)
        sections[current].append((key.strip(), value.strip()))
    return sections


class UiGateHostTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(
            prefix="ui-gate-test-", dir=TMP_ROOT)
        self.tmp = Path(self._tmp.name)
        self.root = self.tmp / "root"
        (self.root / "log_data").mkdir(parents=True)
        (self.root / "rw_data").mkdir(parents=True)
        self.log = self.root / "log_data/debloat-ui-gate.log"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def fake_pidof(self, pids: str) -> Path:
        path = self.tmp / "fake-pidof"
        path.write_text(f"#!/bin/sh\nprintf '%s\\n' {shlex.quote(pids)}\n")
        path.chmod(0o755)
        return path

    def run_gate(self, *, pidof: Path, appear: int = 2, exit_max: int = 2,
                 poll: str = "0.01") -> subprocess.CompletedProcess:
        env = os.environ.copy()
        env.update({
            "UI_GATE_PIDOF": str(pidof),
            "UI_GATE_SLEEP": "/bin/sleep",
            "UI_GATE_APPEAR_TICKS": str(appear),
            "UI_GATE_EXIT_TICKS": str(exit_max),
            "UI_GATE_POLL": poll,
            "UI_GATE_LOG": str(self.log),
        })
        return subprocess.run(
            ["sh", str(WRAPPER)], env=env, text=True,
            capture_output=True, timeout=20)

    def test_manifest_unit_and_dropin_contract(self) -> None:
        manifest = json.loads(MANIFEST.read_text())
        self.assertEqual(manifest["schema"], 2)
        self.assertEqual(manifest["id"], "tweaks-debloat-ui-gate")
        self.assertEqual(manifest["class"], "mod")
        self.assertEqual(manifest["scope"], "system")
        self.assertEqual(manifest["lineage"],
                         "scourge.tweaks-debloat-ui-gate")
        self.assertTrue(manifest["removable"])
        self.assertTrue(manifest["requires_reboot"])
        self.assertEqual(manifest["services"],
                         [{"unit": "fastboot-ui-ready.service", "enable": True}])
        self.assertEqual(manifest["system_changes"], [])
        self.assertEqual(manifest["operations"], [])
        self.assertEqual(manifest["validation"]["level"], "wip")
        controls = manifest["ui"]["contributions"][0]["controls"]
        self.assertEqual(len(controls), 1)
        self.assertEqual(controls[0]["id"], "debloat.ui-gate.enabled")
        self.assertEqual(controls[0]["title"], "Tweak: Debloat - ui-gate")
        self.assertEqual(controls[0]["group"], "Debloat")
        self.assertIs(controls[0]["default"], True)
        self.assertIs(controls[0]["allow_driving"], True)
        files = {f["payload"]: f for f in manifest["files"]}
        self.assertIn("bin/ui-ready-gate.sh", files)
        self.assertIn("bin/debloat-apply.sh", files)
        self.assertIn("systemd/fastboot-ui-ready.service", files)
        wrapper_entry = files["bin/ui-ready-gate.sh"]
        self.assertEqual(wrapper_entry["mode"], 0o755)
        self.assertEqual(wrapper_entry["sha256"],
                         sha256(WRAPPER.read_bytes()))
        unit_entry = files["systemd/fastboot-ui-ready.service"]
        self.assertEqual(unit_entry["destination"],
                         "/etc/systemd/system/fastboot-ui-ready.service")
        self.assertEqual(unit_entry["mode"], 0o644)
        self.assertEqual(unit_entry["sha256"], sha256(UNIT.read_bytes()))
        self.assertEqual(len(files), 3 + len(GATED) + 1)
        for unit in GATED:
            entry = files[f"systemd/dropins/{unit}.conf"]
            self.assertEqual(entry["destination"],
                             f"/app/share/scourge/packages/tweaks-debloat-ui-gate/systemd/dropins/{unit}.conf")
            self.assertEqual(entry["sha256"],
                             sha256((DROPIN_DIR / f"{unit}.conf").read_bytes()))
        serialized = json.dumps(manifest)
        for excluded in EXCLUDED:
            self.assertNotIn(excluded, serialized)
        for forbidden in ("sinon.service", "watchdogd.service"):
            self.assertNotIn(forbidden, serialized)
        self.assertNotIn("generators", serialized)
        self.assertNotIn("/lib/", serialized)
        unit_text = UNIT.read_text()
        for needle in (
            "After=ApplicationLauncher.service",
            "Type=oneshot", "RemainAfterExit=yes", "TimeoutStartSec=30",
            "ExecStart=/bin/sh /app/share/scourge/packages/tweaks-debloat-ui-gate/bin/ui-ready-gate.sh",
            "WantedBy=multi-user.target",
        ):
            self.assertIn(needle, unit_text)
        self.assertNotIn("Type=forking", unit_text)
        self.assertNotIn("DefaultDependencies=no", unit_text)

    def test_dropins_are_safe_additive_and_resets_are_exact(self) -> None:
        actual = {p.stem for p in DROPIN_DIR.glob("*.conf")}
        self.assertEqual(actual, GATED)
        for unit in GATED:
            path = DROPIN_DIR / f"{unit}.conf"
            text = path.read_text()
            self.assertIn("SPDX-FileCopyrightText: 2026 The SCOURGE Project",
                          text)
            sections = parse_dropin(path)
            unit_directives = dict(sections.get("Unit", []))
            self.assertEqual(unit_directives.get("After"),
                             "fastboot-ui-ready.service")
            self.assertEqual(unit_directives.get("Wants"),
                             "fastboot-ui-ready.service")
            self.assertNotIn("Before", unit_directives)
            self.assertNotIn("Requires", unit_directives)
            service = sections.get("Service", [])
            self.assertEqual(len(service), 2 if unit in (
                "busybox-syslog.service", "busybox-klogd.service") else 1)
            keys = [key for key, _ in service]
            self.assertIn("Nice", keys)
            if unit == "busybox-syslog.service":
                self.assertIn(("ExecStartPost", ""), service)
            elif unit == "busybox-klogd.service":
                self.assertIn(("ExecStartPre", ""), service)
            else:
                self.assertNotIn("ExecStartPre", keys)
                self.assertNotIn("ExecStartPost", keys)
        # Strong critical exclusions must never have drop-in dirs in the manifest.
        manifest = json.loads(MANIFEST.read_text())
        for change in manifest["system_changes"]:
            for excluded in EXCLUDED:
                self.assertNotIn(f"/{excluded}.d/", change["destination"])

    def test_wrapper_releases_when_splash_absent(self) -> None:
        pidof = self.fake_pidof("")
        started = time.monotonic()
        result = self.run_gate(pidof=pidof, appear=2, poll="0.01")
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertLess(time.monotonic() - started, 1.0)
        text = self.log.read_text()
        self.assertIn("no early-background within 2 ticks", text)
        self.assertIn("releasing gate", text)

    def test_wrapper_waits_for_splash_exit(self) -> None:
        proc = subprocess.Popen(["/bin/sleep", "0.5"])
        # Reap promptly as a real parent would; otherwise the exited child is
        # a zombie and kill -0 still succeeds.
        threading.Thread(target=proc.wait, daemon=True).start()
        try:
            pidof = self.fake_pidof(str(proc.pid))
            started = time.monotonic()
            result = self.run_gate(
                pidof=pidof, appear=20, exit_max=200, poll="0.01")
            elapsed = time.monotonic() - started
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertGreaterEqual(elapsed, 0.35)
            self.assertLess(elapsed, 3.0)
            text = self.log.read_text()
            self.assertIn(f"early-background pid={proc.pid}", text)
            self.assertIn("early-background exited after", text)
            self.assertNotIn("failsafe", text)
            proc.wait(timeout=5)
        finally:
            if proc.poll() is None:
                proc.kill()
                proc.wait(timeout=5)

    def test_wrapper_failsafe_releases_with_stuck_splash(self) -> None:
        proc = subprocess.Popen(["/bin/sleep", "5"])
        try:
            pidof = self.fake_pidof(str(proc.pid))
            started = time.monotonic()
            result = self.run_gate(
                pidof=pidof, appear=20, exit_max=3, poll="0.01")
            elapsed = time.monotonic() - started
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertLess(elapsed, 2.0)
            text = self.log.read_text()
            self.assertIn("failsafe after 3 ticks", text)
            self.assertIn("early-background still present", text)
        finally:
            proc.kill()
            proc.wait(timeout=5)

    def test_wrapper_log_is_capped_and_stays_in_log_data(self) -> None:
        self.log.write_bytes(b"old line\n" * 5000)
        pidof = self.fake_pidof("")
        result = self.run_gate(pidof=pidof, appear=1, poll="0.01")
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertLessEqual(self.log.stat().st_size, 32768)
        self.assertGreater(self.log.stat().st_size, 50)
        self.assertTrue(self.log.is_file())
        self.assertFalse(any((self.root / "rw_data").iterdir()))
        self.assertIn("no early-background", self.log.read_text())

    def test_wrapper_state_off_releases_immediately(self) -> None:
        state = self.tmp / "ui-gate-state"
        state.parent.mkdir(parents=True, exist_ok=True)
        state.write_text("off\n")
        proc = subprocess.Popen(["/bin/sleep", "5"])
        try:
            pidof = self.fake_pidof(str(proc.pid))
            env = os.environ.copy()
            env.update({
                "UI_GATE_PIDOF": str(pidof),
                "UI_GATE_SLEEP": "/bin/sleep",
                "UI_GATE_APPEAR_TICKS": "50",
                "UI_GATE_EXIT_TICKS": "330",
                "UI_GATE_POLL": "0.03",
                "UI_GATE_LOG": str(self.log),
                "UI_GATE_STATE": str(state),
            })
            started = time.monotonic()
            result = subprocess.run(["sh", str(WRAPPER)], env=env, text=True,
                                    capture_output=True, timeout=5)
            self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
            self.assertLess(time.monotonic() - started, 0.6)
            self.assertIn("debloat toggle off; releasing gate immediately",
                          self.log.read_text())
        finally:
            proc.kill()
            proc.wait(timeout=5)

    def test_wrapper_invalid_tick_limit_releases_safely(self) -> None:
        env = os.environ.copy()
        env.update({
            "UI_GATE_PIDOF": "/bin/false",
            "UI_GATE_APPEAR_TICKS": "bad",
            "UI_GATE_LOG": str(self.log),
        })
        result = subprocess.run(
            ["sh", str(WRAPPER)], env=env, text=True,
            capture_output=True, timeout=10)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("invalid tick limit", self.log.read_text())

    def test_wrapper_syntax(self) -> None:
        result = subprocess.run(["sh", "-n", str(WRAPPER)],
                                text=True, capture_output=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def test_build_manifest_is_reproducible(self) -> None:
        result = subprocess.run(
            ["python3", str(BUILD_MANIFEST)], cwd=ROOT,
            text=True, capture_output=True, timeout=60)
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertIn("reproducible", result.stdout)


if __name__ == "__main__":
    unittest.main(verbosity=2)
