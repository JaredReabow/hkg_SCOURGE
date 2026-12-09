#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manifest shape and refresh tests for the Battery schema-2 package."""

from __future__ import annotations

import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
BATTERY = PACKAGE.parent
BUILD = PACKAGE / "build_bundle.py"
REFRESH = PACKAGE / "refresh_legacy_priors.py"
VENDOR_PINS = json.loads((PACKAGE / "vendor_pins.json").read_text())


def stub_binary(directory: Path) -> Path:
    path = directory / "battery_daemon.stub"
    path.write_text("#!/bin/sh\necho battery-stub\n")
    path.chmod(0o755)
    return path


class ManifestTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = tempfile.TemporaryDirectory(prefix="battery-pkg-", dir="/tmp/opencode")
        cls.root = Path(cls.tmp.name)
        cls.stub = stub_binary(cls.root)
        cls.out = cls.root / "bundle"
        result = subprocess.run(
            [sys.executable, str(BUILD), "--manifest-only", "--out", str(cls.out),
             "--binary", str(cls.stub), "--no-build", "--force"],
            capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(result.stdout + result.stderr)
        cls.manifest = json.loads((cls.out / "manifest.json").read_text())

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def test_identity_and_scope(self) -> None:
        m = self.manifest
        self.assertEqual(m["schema"], 2)
        self.assertEqual(m["id"], "battery")
        self.assertEqual(m["lineage"], "scourge.battery")
        self.assertEqual(m["display_name"], "Battery")
        self.assertEqual(m["class"], "app")
        self.assertEqual(m["scope"], "package")
        self.assertFalse(m["protected"])
        self.assertTrue(m["removable"])
        self.assertFalse(m["requires_reboot"])

    def test_one_adapter_tile(self) -> None:
        ui = self.manifest["ui"]
        self.assertEqual(set(ui), {"tiles"})
        self.assertEqual(len(ui["tiles"]), 1)
        tile = ui["tiles"][0]
        self.assertEqual(tile["tile_id"], "battery")
        self.assertTrue(tile["tile_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/"))
        self.assertTrue(tile["page_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/"))
        self.assertIn("/component/scourge-packages/battery/assets/", tile["icon"])

    def test_relations_use_integer_capability_versions(self) -> None:
        rel = self.manifest["relations"]
        self.assertEqual(rel["requires"], [])
        self.assertEqual(len(rel["conflicts"]), 1)
        conflict = rel["conflicts"][0]
        self.assertEqual(conflict["name"], "scourge.legacy.battery")
        self.assertEqual(conflict["version"], 1)
        self.assertIn(conflict["severity"], {"hard", "soft"})
        self.assertNotIn("kind", conflict)

    def test_vendor_copy_is_strict_and_hash_pinned(self) -> None:
        changes = self.manifest["system_changes"]
        vendor = [c for c in changes if c["kind"] == "vendor-copy"]
        self.assertEqual(len(vendor), 1)
        self.assertEqual(set(vendor[0]), {"kind", "source", "destination",
                                          "sha256", "mode"})
        self.assertEqual(vendor[0]["source"], "/usr/bin/dbus-send")
        self.assertEqual(vendor[0]["destination"],
                         "/rw_data/battery/bin/CANService")
        self.assertEqual(vendor[0]["sha256"],
                         VENDOR_PINS["files"]["/usr/bin/dbus-send"]["sha256"])
        self.assertEqual(vendor[0]["mode"], 0o755)
        self.assertEqual([c["kind"] for c in changes], ["vendor-copy"])

    def test_payload_and_file_hashes_match_disk(self) -> None:
        payload = {item["path"]: item for item in self.manifest["payload"]}
        self.assertEqual(len(payload), 8)
        for entry in self.manifest["files"]:
            member = entry["payload"]
            path = self.out / "payload" / member
            self.assertTrue(path.is_file(), member)
            self.assertEqual(path.stat().st_size, entry["size"])
            import hashlib
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(),
                             entry["sha256"])
            self.assertEqual(payload[member]["sha256"], entry["sha256"])
            self.assertIsInstance(entry["prior"], dict)
            self.assertIn(entry["prior"]["kind"],
                          {"absent", "sha256", "installed", "any_of"})

    def test_no_vendor_bytes_in_payload(self) -> None:
        for entry in self.manifest["payload"]:
            self.assertNotEqual(Path(entry["path"]).name, "CANService")
            self.assertNotEqual(entry["sha256"],
                                VENDOR_PINS["files"]["/usr/bin/dbus-send"]["sha256"])

    def test_service_and_data(self) -> None:
        services = self.manifest["services"]
        self.assertEqual(len(services), 1)
        service = services[0]
        self.assertEqual(service["unit"], "battery-daemon.service")
        self.assertTrue(service["enable"])
        self.assertIn(service["start"], {"try", "require"})
        self.assertFalse(service["runtime_control"])
        self.assertEqual(self.manifest["data"],
                         [{"path": "/rw_data/battery", "purge_on_remove": False}])

    def test_fresh_install_omits_adopt(self) -> None:
        self.assertNotIn("adopt", self.manifest)
        inventory = json.loads((self.out / "adopt_inventory.json").read_text())
        self.assertEqual(inventory["legacy_id"], "battery.legacy")
        self.assertEqual(inventory["inventory_path"], "/rw_data/battery")

    def test_validation_facets_are_objects(self) -> None:
        validation = self.manifest["validation"]
        self.assertIn(validation["level"],
                      {"unvalidated", "offline-validated", "vm-validated",
                       "car-validated", "wip"})
        self.assertNotEqual(validation["level"], "car-validated")
        for facet in validation["facets"]:
            self.assertEqual(set(facet), {"name", "level", "note"})
            self.assertIn(facet["level"],
                          {"unvalidated", "offline-validated", "vm-validated",
                           "car-validated", "wip"})

    def test_no_template_tokens(self) -> None:
        raw = json.dumps(self.manifest)
        self.assertNotIn("{{", raw)

    def test_phase4_inventory_is_written(self) -> None:
        inventory = json.loads((self.out / "adopt_inventory.json").read_text())
        self.assertEqual(inventory["status"], "phase-4-pending")
        names = {component["name"] for component in inventory["components"]}
        self.assertIn("BatteryPage.qml", names)
        self.assertIn("CANService", names)
        daemon = next(c for c in inventory["components"]
                      if c["name"] == "battery_daemon")
        self.assertEqual(daemon["variants"][0]["sha256"],
                         "b16ad049cbc277d823ef9e7ae989f634b605623cba9cf824c1cda9d6c0082b0b")
        self.assertTrue(any(v.get("provisional") for v in daemon["variants"]))

    def test_vendor_source_mismatch_stops(self) -> None:
        fake = self.root / "vendor-dbus-send"
        fake.write_bytes(b"not the vendor binary")
        out = self.root / "should-fail"
        result = subprocess.run(
            [sys.executable, str(BUILD), "--manifest-only", "--out", str(out),
             "--binary", str(self.stub), "--no-build", "--force",
             "--vendor-source", str(fake)],
            capture_output=True, text=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("does not match", result.stdout + result.stderr)

    def test_refresh_priors_appends_without_dropping_old(self) -> None:
        priors = self.root / "priors.json"
        original = json.loads((PACKAGE / "legacy_priors.json").read_text())
        original["files"]["BatteryPage.qml"].append(
            {"sha256": "a" * 64, "size": 1})
        priors.write_text(json.dumps(original))
        result = subprocess.run(
            [sys.executable, str(REFRESH), "--battery-root", str(BATTERY),
             "--priors", str(priors)],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        updated = json.loads(priors.read_text())
        hashes = [v.get("sha256") for v in updated["files"]["BatteryPage.qml"]]
        self.assertIn("a" * 64, hashes)


if __name__ == "__main__":
    unittest.main()
