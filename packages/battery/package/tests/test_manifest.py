#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manifest shape and refresh tests for the Battery schema-2 package."""

from __future__ import annotations

import json
import re
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
BATTERY = PACKAGE.parent
BUILD = PACKAGE / "build_bundle.py"
REFRESH = PACKAGE / "refresh_legacy_priors.py"
MANAGER_CARGO = BATTERY.parent / "manager" / "Cargo.toml"
VENDOR_PINS = json.loads((PACKAGE / "vendor_pins.json").read_text())
# The template must name the platform it was built against. Schema-2 adoption
# shipped in 0.7.0; the 0.8.0 platform adds the consent audit, installed trust
# and home-ui-refresh, so the floor moved with it. Keep this in one place so a
# future bump is a single edit here plus the template.
PENDING_MANAGER_MIN = "0.8.0"


def platform_version() -> str | None:
    """`[workspace.package] version` from the manager workspace, if present."""
    if not MANAGER_CARGO.is_file():
        return None
    section = None
    for line in MANAGER_CARGO.read_text().splitlines():
        stripped = line.strip()
        if stripped.startswith("["):
            section = stripped
            continue
        if section == "[workspace.package]":
            match = re.match(r'version\s*=\s*"([^"]+)"', stripped)
            if match:
                return match.group(1)
    return None


def version_tuple(value: str) -> tuple[int, ...]:
    return tuple(int(part) for part in re.findall(r"\d+", value))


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
        self.assertEqual(m["version"], "2.0.0")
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
        self.assertIs(tile.get("allow_driving"), True)
        self.assertTrue(tile["tile_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/component/scourge-packages/battery/"))
        self.assertTrue(tile["page_qml"].startswith(
            "/app/share/AppHomeScreen/qml_eco3.0/HomeScreen/scourge-packages/battery/"))
        self.assertIn("/component/scourge-packages/battery/assets/", tile["icon"])

    def test_relations_use_integer_capability_versions(self) -> None:
        rel = self.manifest["relations"]
        self.assertEqual(rel["requires"], [{"name": "scourge.power-telemetry", "version": 1}])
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
                         "/app/share/scourge/packages/battery/bin/CANService")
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

    def test_the_tracked_adoption_inventory_is_carried(self) -> None:
        shipped = json.loads((self.out / "adopt_inventory.json").read_text())
        tracked = json.loads((PACKAGE / "adopt_inventory.json").read_text())
        self.assertEqual(shipped, tracked)
        self.assertEqual(shipped["schema"], 2)
        self.assertEqual(shipped["legacy_id"], "battery.legacy")
        self.assertEqual(shipped["inventory_path"], "/rw_data/battery")
        names = {component["name"] for component in shipped["components"]}
        self.assertIn("BatteryPage.qml", names)
        self.assertIn("CANService", names)
        daemon = next(c for c in shipped["components"]
                      if c["name"] == "battery_daemon")
        self.assertEqual(daemon["pin_source"], "legacy_priors:battery_daemon")

    def test_manager_min_is_within_the_platform_floor(self) -> None:
        version = platform_version()
        if version is None:
            self.skipTest("SKIP: packages/manager/Cargo.toml is absent here")
        minimum = self.manifest["manager_min"]
        self.assertRegex(minimum, r"^\d+\.\d+\.\d+$")
        # The template must never promise less than the feature floor, and must
        # never claim a manager version the platform does not provide.
        self.assertGreaterEqual(
            version_tuple(minimum), version_tuple(PENDING_MANAGER_MIN),
            f"the template is at {minimum}: manager_min must be at least "
            f"{PENDING_MANAGER_MIN} for the shipped platform")
        self.assertLessEqual(
            version_tuple(minimum), version_tuple(version),
            f"manager_min {minimum} claims a manager newer than the platform "
            f"{version}")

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

    def test_tracked_priors_are_current(self) -> None:
        priors = self.root / "tracked-priors.json"
        priors.write_bytes((PACKAGE / "legacy_priors.json").read_bytes())
        result = subprocess.run(
            [sys.executable, str(REFRESH), "--battery-root", str(BATTERY),
             "--priors", str(priors)],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertEqual(
            priors.read_bytes(), (PACKAGE / "legacy_priors.json").read_bytes(),
            "legacy_priors.json is stale: rerun refresh_legacy_priors.py "
            "after the tracked artifact change")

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
