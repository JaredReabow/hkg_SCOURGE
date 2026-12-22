#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Intake tests for owner-provided legacy Battery assets (P2.1).

The tracked manifest is never mutated: each scenario copies it into a
temporary directory and rewrites the `battery_daemon` entry into a synthetic
inline-pinned owner asset. The real owner daemon is only consulted when
BATTERY_LEGACY_DAEMON is set, and that case skips with a clear message.
"""

from __future__ import annotations

import json
import os
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
TOOL = PACKAGE / "legacy_assets.py"
MANIFEST = PACKAGE / "legacy_assets.json"
ARTIFACT = PACKAGE.parent / "artifacts"
TEST_ENV = "BATTERY_LEGACY_TEST_ASSET"
TEST_ID = "battery_daemon"
BASE = Path("/tmp/opencode") if Path("/tmp/opencode").is_dir() else None

sys.path.insert(0, str(PACKAGE))
import legacy_assets  # noqa: E402  (single source for the host-path rule)


def clean_env(**extra: str) -> dict[str, str]:
    """The ambient environment without any stale BATTERY_LEGACY_* variable."""
    env = {key: value for key, value in os.environ.items()
           if not key.startswith("BATTERY_LEGACY_")}
    env.update(extra)
    return env


def run(*args: str, env: dict[str, str] | None = None) -> subprocess.CompletedProcess[str]:
    return subprocess.run([sys.executable, str(TOOL), *args],
                          capture_output=True, text=True,
                          env=env or clean_env(), cwd=str(PACKAGE.parents[2]))


class IntakeTests(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory(prefix="battery-intake-", dir=BASE)
        self.root = Path(self._tmp.name)
        self.asset = self.root / "synthetic_daemon"
        self.asset.write_bytes(b"#!/bin/sh\necho synthetic legacy daemon\n")
        self.asset.chmod(0o755)
        self.manifest = self.root / "legacy_assets.json"
        self.write_manifest()

    def tearDown(self) -> None:
        self._tmp.cleanup()

    # -- helpers -----------------------------------------------------------
    def write_manifest(self, mutate=None) -> None:
        data = json.loads(MANIFEST.read_text())
        for entry in data["assets"]:
            if entry["id"] != TEST_ID:
                continue
            entry["env"] = TEST_ENV
            entry["pin_source"] = "inline"
            entry["sha256"] = legacy_assets.sha256_path(self.asset)
            entry["size"] = self.asset.stat().st_size
            entry["set_source"] = f"owner-asset:{entry['sha256']}"
        if mutate is not None:
            mutate(data)
        self.manifest.write_text(json.dumps(data, indent=2) + "\n")

    def env(self) -> dict[str, str]:
        return clean_env(**{TEST_ENV: str(self.asset)})

    def report_path(self) -> Path:
        return self.root / "out" / legacy_assets.REPORT_NAME

    # -- P2.1 acceptance ---------------------------------------------------
    def test_valid_owner_asset_accepted(self) -> None:
        result = run("check", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        data = json.loads(run("check", "--manifest", str(self.manifest),
                              "--json", env=self.env()).stdout)
        daemon = data["assets"][0]
        self.assertEqual(daemon["id"], TEST_ID)
        self.assertEqual(daemon["status"], "verified")
        self.assertEqual(daemon["capture_status"], "owner-provided")
        self.assertTrue(daemon["set_source"].startswith("owner-asset:"))
        self.assertEqual(daemon["observed"]["mode"], "0755")
        self.assertEqual(data["status"], "ok")

    def test_installer_prior_variant_accepted(self) -> None:
        page = ARTIFACT / "qml/AppHomeScreen/qml_eco3.0/HomeScreen/BatteryPage.qml"
        if not page.is_file():
            self.skipTest("tracked BatteryPage.qml artifact is absent")
        env = clean_env(**{TEST_ENV: str(self.asset),
                           "BATTERY_LEGACY_PAGE_QML": str(page)})
        result = run("check", "--manifest", str(self.manifest), env=env)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        data = json.loads(run("check", "--manifest", str(self.manifest),
                              "--json", env=env).stdout)
        page_record = [a for a in data["assets"] if a["id"] == "BatteryPage.qml"][0]
        self.assertEqual(page_record["status"], "verified")
        self.assertEqual(page_record["capture_status"], "installer-prior")

    def test_tracked_pin_rejects_arbitrary_bytes(self) -> None:
        result = run("check", "--manifest", str(MANIFEST),
                     env=clean_env(BATTERY_LEGACY_DAEMON=str(self.asset)))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("not a recorded prior", result.stderr)

    def test_wrong_hash_rejected(self) -> None:
        self.asset.write_bytes(b"#!/bin/sh\necho a different legacy daemon\n")
        self.asset.chmod(0o755)
        result = run("record", "--manifest", str(self.manifest),
                     "--out", str(self.root / "out"), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("not a recorded prior", result.stderr)
        self.assertFalse(self.report_path().exists(),
                         "a failed intake must not leave a report")

    def test_wrong_size_rejected(self) -> None:
        size = self.asset.stat().st_size

        def bump(data: dict) -> None:
            for entry in data["assets"]:
                if entry["id"] == TEST_ID:
                    entry["size"] = size + 1

        self.write_manifest(bump)
        result = run("check", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("not a recorded prior", result.stderr)

    def test_wrong_mode_rejected(self) -> None:
        self.asset.chmod(0o700)
        result = run("check", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("mode mismatch", result.stderr)

    def test_missing_required_asset_rejected(self) -> None:
        result = run("record", "--manifest", str(self.manifest),
                     "--out", str(self.root / "out"), env=clean_env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn(TEST_ENV, result.stderr)
        self.assertIn("missing required asset", result.stderr)
        self.assertFalse(self.report_path().exists())

    def test_remote_source_rejected(self) -> None:
        result = run("check", "--manifest", str(self.manifest),
                     env=clean_env(**{TEST_ENV: "user@host:/tmp/daemon"}))
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("remote sources are not supported", result.stderr)

    # -- capture-pending never becomes production --------------------------
    def test_capture_pending_does_not_become_a_production_set(self) -> None:
        data = json.loads(MANIFEST.read_text())
        statuses = {entry["set_id"]: entry for entry in data["sets"]}
        self.assertEqual(sorted(statuses), ["S1", "S2"])
        for entry in statuses.values():
            self.assertEqual(entry["capture_status"], "capture-pending")
            self.assertEqual(entry["set_source"], "capture-pending")
            self.assertFalse(entry["production"])
            self.assertTrue(entry["blocked_by"])
        result = run("validate", "--require-production")
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("production required", result.stderr)

    def test_pending_set_cannot_be_marked_production(self) -> None:
        def promote(data: dict) -> None:
            data["sets"][0]["production"] = True

        self.write_manifest(promote)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("capture-pending set cannot become production", result.stderr)

    def test_lab_only_hash_is_never_a_set_source(self) -> None:
        def lab(data: dict) -> None:
            data["sets"][1]["set_source"] = (
                "owner-asset:d8aeac69860dcdccc2c70879ad0b050bb4a59227428d79b45929652e25f561af")

        self.write_manifest(lab)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("lab-only bytes are never a set_source", result.stderr)

    def test_provisional_daemon_variant_is_not_accepted(self) -> None:
        def provisional(data: dict) -> None:
            for entry in data["assets"]:
                if entry["id"] == TEST_ID:
                    entry["pin_source"] = "legacy_priors:battery_daemon"
                    entry["sha256"] = (
                        "d8aeac69860dcdccc2c70879ad0b050bb4a59227428d79b45929652e25f561af")
                    entry["size"] = 1199192

        self.write_manifest(provisional)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("does not match legacy_priors.json", result.stderr)

    def test_set_members_reject_cross_product(self) -> None:
        prior = ("bb55832936fad7bc4f8cbdc719c6d41ee5b11b29f921100801b90072b41c0cc0")
        other = ("17fc8bf24569a0bc0a5b6fd1c8adaf46ef72f0563c921b063d9b443486c5fb86")

        def alternatives(data: dict) -> None:
            data["sets"][1]["members"]["BatteryPage.qml"] = {"any_of": [prior, other]}

        self.write_manifest(alternatives)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("cross-product", result.stderr)

        def list_members(data: dict) -> None:
            data["sets"][1]["members"]["BatteryPage.qml"] = [prior, other]

        self.write_manifest(list_members)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("cross-product", result.stderr)

    def test_set_member_must_be_a_recorded_prior(self) -> None:
        def invented(data: dict) -> None:
            data["sets"][1]["members"]["BatteryPage.qml"] = {
                "sha256": "0" * 64, "size": 93386}

        self.write_manifest(invented)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("not a recorded prior", result.stderr)

    # -- no host paths, no car, no writes outside --out --------------------
    def test_no_absolute_host_path_in_tracked_manifest(self) -> None:
        text = MANIFEST.read_text()
        self.assertEqual(legacy_assets.host_path_lines(text), [])
        self.assertNotIn("://", text)
        data = json.loads(text)
        for entry in data["assets"]:
            self.assertFalse(entry["path"].startswith("/"), entry["id"])
            self.assertNotIn("..", Path(entry["path"]).parts, entry["id"])
            self.assertTrue(entry["env"].startswith("BATTERY_LEGACY_"))
        for entry in data["historical_priors"]:
            self.assertFalse(entry["artifact"].startswith("/"))
        for entry in data["sets"]:
            self.assertFalse(str(entry["set_source"]).startswith("/"))

    def test_absolute_path_in_a_manifest_is_refused(self) -> None:
        host_path = os.sep.join(["", "home", "owner", "battery_daemon"])

        def absolute_path(data: dict) -> None:
            for entry in data["assets"]:
                if entry["id"] == TEST_ID:
                    entry["path"] = host_path

        self.write_manifest(absolute_path)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("logical relative name", result.stderr)

        def host_path_note(data: dict) -> None:
            data["notes"] = host_path

        self.write_manifest(host_path_note)
        result = run("validate", "--manifest", str(self.manifest), env=self.env())
        self.assertEqual(result.returncode, 1, result.stdout + result.stderr)
        self.assertIn("absolute host path", result.stderr)

    def test_report_carries_no_host_path(self) -> None:
        result = run("record", "--manifest", str(self.manifest),
                     "--out", str(self.root / "out"), env=self.env())
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        report = self.report_path().read_text()
        self.assertEqual(legacy_assets.host_path_lines(report), [])
        self.assertNotIn("/tmp/", report)
        self.assertNotIn(str(self.root), report)
        self.assertNotIn(str(self.asset), report)
        data = json.loads(report)
        self.assertEqual(data["status"], "ok")
        self.assertEqual(data["assets"][0]["observed"]["sha256"],
                         legacy_assets.sha256_path(self.asset))

    def test_output_directory_inside_repository_is_refused(self) -> None:
        result = run("record", "--manifest", str(self.manifest),
                     "--out", str(PACKAGE / "intake-out"), env=self.env())
        self.assertEqual(result.returncode, 2, result.stdout + result.stderr)
        self.assertIn("outside the repository", result.stderr)
        self.assertFalse((PACKAGE / "intake-out").exists())

    def test_tool_cannot_reach_the_car(self) -> None:
        source = TOOL.read_text()
        for forbidden in ("import subprocess", "import socket", "import urllib",
                          "import http", "paramiko", "os.system", "popen",
                          "scp ", "rsync"):
            self.assertNotIn(forbidden, source, forbidden)
        self.assertEqual(source.count("write_text"), 1,
                         "the tool must write exactly one artifact")

    # -- the real owner asset, when the owner supplies it ------------------
    def test_real_owner_daemon_verified(self) -> None:
        daemon = os.environ.get("BATTERY_LEGACY_DAEMON")
        if not daemon or not Path(daemon).is_file():
            self.skipTest("SKIP: set BATTERY_LEGACY_DAEMON to the owner's "
                          "released legacy battery_daemon (b16a...)")
        result = run("check", env=clean_env(BATTERY_LEGACY_DAEMON=daemon))
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        data = json.loads(run("check", "--json",
                              env=clean_env(BATTERY_LEGACY_DAEMON=daemon)).stdout)
        daemon_record = [a for a in data["assets"] if a["id"] == TEST_ID][0]
        self.assertEqual(daemon_record["status"], "verified")
        self.assertEqual(daemon_record["observed"]["sha256"],
                         "b16ad049cbc277d823ef9e7ae989f634b605623cba9cf824c1cda9d6c0082b0b")
        self.assertEqual(daemon_record["observed"]["size"], 1165576)


if __name__ == "__main__":
    unittest.main()
