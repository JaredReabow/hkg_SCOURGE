#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Signed-bundle tests for the Battery schema-2 package."""

from __future__ import annotations

import json
import secrets
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

PACKAGE = Path(__file__).resolve().parents[1]
BATTERY = PACKAGE.parent
BUILDER = PACKAGE / "build_bundle.py"
sys.path.insert(0, str(PACKAGE))
import manifest_lib  # noqa: E402


class BundleTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        cls.tmp = tempfile.TemporaryDirectory(prefix="battery-bundle-", dir="/tmp/opencode")
        cls.root = Path(cls.tmp.name)
        cls.stub = cls.root / "battery_daemon"
        cls.stub.write_text("#!/bin/sh\necho battery-stub\n")
        cls.stub.chmod(0o755)
        cls.out = cls.root / "bundle"
        cls.seed = secrets.token_hex(32)
        cls.key_id = "battery-test"
        result = subprocess.run(
            [sys.executable, str(BUILDER), "--out", str(cls.out),
             "--binary", str(cls.stub), "--no-build",
             "--seed-hex", cls.seed, "--key-id", cls.key_id],
            capture_output=True, text=True,
        )
        if result.returncode != 0:
            raise AssertionError(result.stdout + result.stderr)
        cls.public_pem = cls.root / "public.pem"
        manifest_lib.public_key_pem_from_seed(cls.seed, cls.public_pem)

    @classmethod
    def tearDownClass(cls) -> None:
        cls.tmp.cleanup()

    def test_bundle_layout(self) -> None:
        self.assertTrue((self.out / "manifest.json").is_file())
        self.assertTrue((self.out / "manifest.sig").is_file())
        self.assertTrue((self.out / "payload/bin/battery_daemon").is_file())
        self.assertTrue((self.out / "payload/qml/HomeScreen/scourge-packages/battery/Page.qml").is_file())
        self.assertTrue((self.out / "payload/systemd/battery-daemon.service").is_file())
        self.assertTrue((self.out / "README.txt").is_file())
        self.assertTrue((self.out / "SHA256SUMS").is_file())
        self.assertTrue((self.out / "adopt_inventory.json").is_file())

    def test_signature_verifies(self) -> None:
        self.assertTrue(manifest_lib.verify_manifest_signature(self.out, self.public_pem))

    def test_checksums_verify(self) -> None:
        result = subprocess.run(["sha256sum", "-c", "SHA256SUMS"],
                                cwd=self.out, capture_output=True, text=True)
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)

    def test_no_vendor_bytes_shipped(self) -> None:
        for path in (self.out / "payload").rglob("*"):
            if path.is_file():
                self.assertNotEqual(path.name, "CANService")
        manifest = json.loads((self.out / "manifest.json").read_text())
        self.assertTrue(any(c["kind"] == "vendor-copy"
                            for c in manifest["system_changes"]))

    def test_tampered_manifest_fails_signature(self) -> None:
        tampered = self.root / "tampered"
        shutil.copytree(self.out, tampered)
        with (tampered / "manifest.json").open("a") as handle:
            handle.write("\n")
        self.assertFalse(manifest_lib.verify_manifest_signature(tampered, self.public_pem))

    def test_signing_is_required_by_default(self) -> None:
        out = self.root / "unsigned-default"
        result = subprocess.run(
            [sys.executable, str(BUILDER), "--out", str(out),
             "--binary", str(self.stub), "--no-build"],
            capture_output=True, text=True,
        )
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("--seed-hex", result.stdout + result.stderr)

    def test_explicit_unsigned_local_mode(self) -> None:
        out = self.root / "unsigned"
        result = subprocess.run(
            [sys.executable, str(BUILDER), "--out", str(out), "--unsigned",
             "--binary", str(self.stub), "--no-build"],
            capture_output=True, text=True,
        )
        self.assertEqual(result.returncode, 0, result.stdout + result.stderr)
        self.assertFalse((out / "manifest.sig").exists())
        self.assertIn("UNSIGNED", (out / "README.txt").read_text())


if __name__ == "__main__":
    unittest.main()
