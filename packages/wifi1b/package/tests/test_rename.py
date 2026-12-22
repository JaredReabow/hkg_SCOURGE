#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Rename/source and daemon identity tests for the `wifi` package."""
from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
LEGACY = ROOT.parent
COMMON = LEGACY.parent / "common"


class RenameTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="wifi-rename-", dir="/tmp/opencode"))
        self.src = self.tmp / "src"
        result = subprocess.run(
            [sys.executable, str(ROOT / "scripts/rename_source.py"),
             "--legacy-root", str(LEGACY), "--out", str(self.src)],
            capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def test_generated_files(self) -> None:
        names = {p.relative_to(self.src).as_posix() for p in self.src.rglob("*")
                 if p.is_file()}
        self.assertIn("wifi_daemon.c", names)
        self.assertIn("wifi_backend.inc", names)
        self.assertNotIn("wifi1b_qmlpatch.c", names)
        self.assertIn("Makefile", names)
        report = json.loads((self.src / "rename-report.json").read_text())
        self.assertEqual(report["forbidden"], [])

    def test_no_legacy_identity(self) -> None:
        for path in self.src.rglob("*"):
            if not path.is_file() or path.name == "rename-report.json":
                continue
            text = path.read_text(encoding="utf-8", errors="replace")
            for token in ("wifi1b", "Wifi1b", "WIFI1B"):
                self.assertNotIn(token, text, path)

    def test_identity_constants(self) -> None:
        daemon = (self.src / "wifi_daemon.c").read_text(encoding="utf-8")
        self.assertIn('#define APP_DIR        "/rw_data/wifi"', daemon)
        self.assertIn('"wifi:x:0:0:WiFi:/rw_data/wifi/home:/bin/sh"', daemon)
        self.assertTrue('\\"app\\":\\"wifi\\"' in daemon)
        self.assertTrue('radio_configure("", "");' in daemon)
        self.assertTrue('WIFI_APP_SSH' in daemon)
        self.assertTrue('WIFI_APP_CP' in daemon)
        self.assertIn('"/run/wifi/active"', (self.src / "wifi_backend.inc").read_text())
        self.assertIn("/run/wifi/carplay/rx.sock",
                      (self.src / "carplay/cp_spp_rx.h").read_text())

    def test_daemon_compiles_and_reports_wifi(self) -> None:
        binary = self.tmp / "wifi_daemon_test"
        app = self.tmp / "app"
        app.mkdir()
        cmd = [
            "gcc", "-O2", "-Wall", "-Wextra", "-Wno-unused-parameter",
            "-Wno-format-truncation", "-Wno-unused-function",
            "-Wno-unused-variable", "-Wno-unused-but-set-variable", "-DWIFI_TEST",
            f'-DAPP_DIR="{app}"', f'-DRADIO_OWNER_PATH="{self.tmp / "radio"}"',
            f'-DWIFI_USB0_SYSFS="{self.tmp / "usb0"}"',
            f'-DUSB0_RULE_PATH="{self.tmp / "99-opi-usb0.rules"}"',
            '-DWIFI_BUILD_ID="test"', "-static", "-I", str(COMMON),
            "-o", str(binary), str(self.src / "wifi_daemon.c"),
        ]
        subprocess.run(cmd, check=True, timeout=120)
        status = subprocess.run([str(binary), "--status"], capture_output=True,
                                text=True, check=True, timeout=20)
        data = json.loads(status.stdout)
        self.assertEqual(data["app"], "wifi")
        self.assertEqual(data["backend"], "static_supplicant")
        self.assertEqual(data["mode"], "off")
        self.assertEqual(data["carplay_control"], "wifi")
        strings = subprocess.run(["grep", "-a", "-c", "wifi1b", str(binary)],
                                capture_output=True, text=True)
        self.assertEqual(strings.stdout.strip(), "0", "legacy identity in daemon binary")
        self.assertEqual(data["ssh_port"], 2224)

    def test_rename_check_mode(self) -> None:
        result = subprocess.run(
            [sys.executable, str(ROOT / "scripts/rename_source.py"),
             "--legacy-root", str(LEGACY), "--out", str(self.src), "--check"],
            capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stderr)


if __name__ == "__main__":
    unittest.main()
