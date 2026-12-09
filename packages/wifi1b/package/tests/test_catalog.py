#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Offline tests for the schema-2 Wifi1b adoption catalog generator.

The generator never invents a hash, a size or a mode, so these tests pin what
it does with each inventory shape: the shipped template cannot pin an A1 row
(unresolved placeholders + no size column) and writes no catalog, a captured
inventory produces one complete set, and a captured inventory that is missing
the size column produces a `capture-pending` set that `adopt` refuses.
"""

from __future__ import annotations

import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
GENERATOR = PACKAGE / "scripts/generate_catalog.py"
TEMPLATE = PACKAGE / "inventory" / "wifi1b.inventory.tsv"


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


class GenerateCatalogTest(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = tempfile.TemporaryDirectory(prefix="wifi-catalog-")
        self.root = Path(self.tmp.name)
        self.out = self.root / "catalog/legacy_catalog.json"
        self.inventory = self.root / "captured.inventory.tsv"

    def tearDown(self) -> None:
        self.tmp.cleanup()

    def run_generator(self) -> tuple[subprocess.CompletedProcess[str], dict]:
        proc = subprocess.run(
            [sys.executable, str(GENERATOR),
             "--inventory", str(self.inventory), "--out", str(self.out)],
            capture_output=True, text=True,
        )
        self.assertEqual(proc.returncode, 0, proc.stderr)
        return proc, json.loads(proc.stdout)

    def write_inventory(self, rows: list[str]) -> None:
        self.inventory.parent.mkdir(parents=True, exist_ok=True)
        self.inventory.write_text("\n".join(rows) + "\n", encoding="utf-8")

    def test_template_cannot_pin_an_a1_row_and_writes_no_catalog(self) -> None:
        self.inventory.write_text(TEMPLATE.read_text(encoding="utf-8"),
                                  encoding="utf-8")
        _proc, report = self.run_generator()
        self.assertIsNone(report["catalog"])
        self.assertEqual(report["capture_status"], "not-representable")
        self.assertFalse(self.out.exists())
        reasons = {entry["path"]: entry["reason"] for entry in report["excluded"]}
        # Host QML and drop-ins are A2, not A1.
        self.assertIn("A2 `migrate`", reasons[
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml"])
        self.assertIn("A2 `migrate`", reasons[
            "/etc/systemd/system/carplay_mdnsd.service.d/60-wifi1b-foreground.conf"])
        self.assertNotIn("/etc/systemd/system/wifi1b-daemon.service", reasons)

    def test_captured_inventory_emits_one_complete_set(self) -> None:
        daemon = b"daemon-bytes\n"
        patcher = b"patcher\n"
        unit = b"[Unit]\nDescription=wifi1b\n"
        self.write_inventory([
            "# captured",
            f"managed\t/rw_data/wifi1b/wifi1b_daemon\t{sha256(daemon)}\t755\td\t{len(daemon)}",
            f"managed\t/rw_data/wifi1b/bin/wifi1b_qmlpatch\t{sha256(patcher)}\t755\tp\t{len(patcher)}",
            f"managed\t/etc/systemd/system/wifi1b-daemon.service\t{sha256(unit)}\t644\tu\t{len(unit)}",
            "managed\t/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml\t"
            f"{sha256(b'qml')}\t644\tqml\t3",
        ])
        _proc, report = self.run_generator()
        self.assertEqual(report["capture_status"], "captured")
        catalog = json.loads(self.out.read_text())
        self.assertEqual(catalog["schema"], 2)
        package = catalog["packages"][0]
        self.assertEqual(package["service"], "wifi1b-daemon.service")
        self.assertEqual(package["inventory_path"], "/rw_data/wifi1b")
        files = {entry["path"]: entry for entry in package["sets"][0]["files"]}
        self.assertEqual(files["/rw_data/wifi1b/wifi1b_daemon"]["sha256"], sha256(daemon))
        self.assertEqual(files["/rw_data/wifi1b/wifi1b_daemon"]["size"], len(daemon))
        self.assertEqual(files["/rw_data/wifi1b/wifi1b_daemon"]["mode"], 0o755)
        external = package["sets"][0]["external_files"]
        self.assertEqual([entry["path"] for entry in external],
                         ["/etc/systemd/system/wifi1b-daemon.service"])
        # The unit path's basename is the declared service, so the manager's
        # cross-check passes.
        self.assertEqual(Path(external[0]["path"]).name, package["service"])
        # /app is A2: neither a set file nor an external file.
        self.assertNotIn("/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/Wifi1bPage.qml",
                         [entry["path"] for entry in package["sets"][0]["files"]])
        self.assertEqual(package["sets"][0]["capture_status"], "captured")

    def test_missing_size_is_blocking_not_invented(self) -> None:
        self.write_inventory([
            f"managed\t/rw_data/wifi1b/wifi1b_daemon\t{sha256(b'daemon')}\t755\tpinned\t6",
            f"managed\t/rw_data/wifi1b/bin/wifi1b_qmlpatch\t{sha256(b'patcher')}\t755\tno size",
        ])
        _proc, report = self.run_generator()
        self.assertEqual(report["capture_status"], "capture-pending")
        self.assertEqual(
            [entry["path"] for entry in report["blocking"]],
            ["/rw_data/wifi1b/bin/wifi1b_qmlpatch"],
        )
        self.assertEqual(report["blocking"][0]["reason"],
                         "the captured inventory has no size column for this row")
        catalog = json.loads(self.out.read_text())
        entry = catalog["packages"][0]["sets"][0]
        self.assertEqual(entry["capture_status"], "capture-pending")
        self.assertEqual([item["path"] for item in entry["files"]],
                         ["/rw_data/wifi1b/wifi1b_daemon"])

    def test_any_of_list_is_blocked(self) -> None:
        self.write_inventory([
            f"managed\t/rw_data/wifi1b/wifi1b_daemon\t{sha256(b'a')},{sha256(b'b')}\t755\ttwo\t1",
        ])
        _proc, report = self.run_generator()
        self.assertIsNone(report["catalog"])
        self.assertEqual(report["blocking"][0]["reason"],
                         "schema 2 needs exactly one sha256, not an any_of list")


if __name__ == "__main__":
    unittest.main()
