#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manifest, generator and schema-shape tests for the `wifi` package."""
from __future__ import annotations

import hashlib
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))
import validate_manifest  # noqa: E402


def sha256(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def make_payload(directory: Path) -> None:
    specs = json.loads((ROOT / "files.json").read_text(encoding="utf-8"))["files"]
    for spec in specs:
        path = directory / spec["payload"]
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(("fixture:" + spec["payload"] + "\n").encode())


def run_generator(payload: Path, out: Path, *extra: str) -> subprocess.CompletedProcess:
    return subprocess.run(
        [sys.executable, str(SCRIPTS / "generate_manifest.py"),
         "--payload", str(payload), "--out", str(out), *extra],
        capture_output=True, text=True)


class ManifestTests(unittest.TestCase):
    def test_template_shape(self) -> None:
        manifest = json.loads((ROOT / "manifest.template.json").read_text(encoding="utf-8"))
        self.assertEqual(manifest["schema"], 2)
        self.assertEqual(manifest["id"], "wifi")
        self.assertEqual(manifest["display_name"], "WiFi")
        self.assertEqual(manifest["lineage"], "scourge.wifi")
        self.assertEqual(manifest["class"], "app")
        self.assertEqual(manifest["scope"], "system")
        self.assertEqual(manifest["adopt"], {
            "legacy_id": "wifi1b", "inventory_path": "/rw_data/wifi1b"})
        self.assertIn("wifi1b", manifest["relations"]["replaces"])
        self.assertEqual(manifest["services"][0]["unit"], "wifi-daemon.service")
        self.assertEqual(manifest["services"][0]["start"], "try")
        self.assertTrue(manifest["services"][0]["runtime_control"])
        changes = {c["kind"] for c in manifest["system_changes"]}
        self.assertIn("wifi-namespace-migrate", changes)
        tile = manifest["ui"]["tiles"][0]
        self.assertEqual(tile["tile_id"], "wifi")
        self.assertTrue(tile["tile_qml"].endswith("/scourge-packages/wifi/Tile.qml"))
        self.assertTrue(tile["page_qml"].endswith("/scourge-packages/wifi/Page.qml"))
        self.assertEqual(tile["icon"],
                         "/app/share/AppHomeScreen/qml_eco3.0/component/"
                         "scourge-packages/wifi/assets/wifi_icon_n.png")

    def test_template_has_no_fake_hashes(self) -> None:
        for name in ("manifest.template.json", "files.json",
                     "inventory/wifi1b.inventory.tsv"):
            text = (ROOT / name).read_text(encoding="utf-8")
            # The template may carry placeholders and @AUTO tokens, but never
            # a concrete 64-hex digest.
            import re
            self.assertIsNone(re.search(r"\b[0-9a-f]{64}\b", text.lower()), name)

    def test_service_unit_is_in_files_spec(self) -> None:
        files = json.loads((ROOT / "files.json").read_text(encoding="utf-8"))["files"]
        destinations = {item["destination"] for item in files}
        self.assertIn("/etc/systemd/system/wifi-daemon.service", destinations)

    def test_prior_any_of_placeholders_exist(self) -> None:
        files = json.loads((ROOT / "files.json").read_text(encoding="utf-8"))["files"]
        any_of = [item for item in files if item["prior"]["kind"] == "any_of"]
        self.assertGreaterEqual(len(any_of), 3)
        values = [v for item in any_of for v in item["prior"]["values"]]
        self.assertTrue(any(v.startswith("__PRIOR_") for v in values))
        self.assertTrue(any(v.startswith("@LEGACY_") for v in values))

    def test_fresh_generator_and_shape(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-manifest-", dir="/tmp/opencode") as td:
            payload = Path(td) / "payload"
            payload.mkdir()
            make_payload(payload)
            out = Path(td) / "manifest.json"
            result = run_generator(payload, out, "--profile", "fresh")
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(validate_manifest.validate(manifest), [])
            payload_by_path = {p["path"]: p for p in manifest["payload"]}
            for item in manifest["files"]:
                self.assertEqual(item["sha256"], payload_by_path[item["payload"]]["sha256"])
                self.assertEqual(item["size"], payload_by_path[item["payload"]]["size"])
                self.assertEqual(item["prior"], {"kind": "absent"})
            self.assertNotIn("__", out.read_text(encoding="utf-8"))
            self.assertNotIn("@LEGACY", out.read_text(encoding="utf-8"))

    def test_migrate_generator_uses_captured_prior(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-manifest-", dir="/tmp/opencode") as td:
            payload = Path(td) / "payload"
            payload.mkdir()
            make_payload(payload)
            prior = {
                "WIFI1B_DAEMON": [sha256(b"daemon")],
                "WIFI1B_DROPBEAR": [sha256(b"dropbear")],
            }
            prior_path = Path(td) / "prior.json"
            prior_path.write_text(json.dumps(prior), encoding="utf-8")
            out = Path(td) / "manifest.json"
            result = run_generator(payload, out, "--profile", "migrate",
                                   "--prior-map", str(prior_path))
            self.assertEqual(result.returncode, 0, result.stderr)
            manifest = json.loads(out.read_text(encoding="utf-8"))
            self.assertEqual(validate_manifest.validate(manifest), [])
            by_dest = {f["destination"]: f for f in manifest["files"]}
            self.assertEqual(by_dest["/rw_data/wifi/wifi_daemon"]["prior"]["values"],
                             [sha256(b"daemon")])
            self.assertEqual(by_dest["/rw_data/wifi/bin/dropbearmulti"]["prior"]["values"],
                             [sha256(b"dropbear")])
            connman = by_dest[
                "/etc/systemd/system/connman.service.d/60-scourge-nodevice.conf"]
            self.assertEqual(connman["prior"]["kind"], "any_of")
            expected = sha256((ROOT.parent / "artifacts/systemd/60-connman-nodevice.conf")
                              .read_bytes())
            self.assertIn(expected, connman["prior"]["values"])

    def test_migrate_generator_requires_prior(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-manifest-", dir="/tmp/opencode") as td:
            payload = Path(td) / "payload"
            payload.mkdir()
            make_payload(payload)
            result = run_generator(payload, Path(td) / "manifest.json",
                                   "--profile", "migrate")
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("prior", result.stderr.lower())

    def test_generator_rejects_unknown_payload(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-manifest-", dir="/tmp/opencode") as td:
            payload = Path(td) / "payload"
            payload.mkdir()
            result = run_generator(payload, Path(td) / "manifest.json")
            self.assertNotEqual(result.returncode, 0)

    def test_validator_rejects_legacy_service_start(self) -> None:
        manifest = json.loads((ROOT / "manifest.template.json").read_text(encoding="utf-8"))
        manifest["services"][0]["start"] = False
        errors = validate_manifest.validate(manifest)
        self.assertTrue(any("start" in error for error in errors), errors)

    def test_validator_rejects_bad_facet_name(self) -> None:
        manifest = json.loads((ROOT / "manifest.template.json").read_text(encoding="utf-8"))
        manifest["validation"]["facets"][0]["name"] = "Manifest/Build"
        errors = validate_manifest.validate(manifest)
        self.assertTrue(any("facet" in error for error in errors), errors)

    def test_inventory_strict_and_unresolved(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-inv-", dir="/tmp/opencode") as td:
            out = Path(td) / "inv.tsv"
            result = subprocess.run(
                [sys.executable, str(SCRIPTS / "generate_inventory.py"),
                 "--out", str(out), "--strict"],
                capture_output=True, text=True)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn("unresolved", result.stderr.lower())
            self.assertIn("__PRIOR_", out.read_text(encoding="utf-8"))

    def test_inventory_auto_hashes_match_legacy(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-inv-", dir="/tmp/opencode") as td:
            out = Path(td) / "inv.tsv"
            prior = Path(td) / "prior.json"
            prior.write_text(json.dumps({
                "WIFI1B_DAEMON": [sha256(b"d")],
                "WIFI1B_QMLPATCH": [sha256(b"q")],
                "WIFI1B_DROPBEAR": [sha256(b"b")],
            }), encoding="utf-8")
            result = subprocess.run(
                [sys.executable, str(SCRIPTS / "generate_inventory.py"),
                 "--prior-map", str(prior), "--out", str(out), "--strict"],
                capture_output=True, text=True)
            self.assertEqual(result.returncode, 0, result.stderr)
            text = out.read_text(encoding="utf-8")
            expected = sha256((ROOT.parent / "artifacts/systemd/wifi1b-daemon.service")
                              .read_bytes())
            self.assertIn(expected, text)
            data = "\n".join(line for line in text.splitlines()
                             if not line.startswith("#"))
            self.assertNotIn("__PRIOR_", data)


if __name__ == "__main__":
    unittest.main()
