#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Manifest and hash-gate checks for the scourge-shot bundle."""

from __future__ import annotations

import json
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
VERIFY = ROOT / "scripts" / "verify_bundle.py"


class ManifestTests(unittest.TestCase):
    def run_verify(self, directory: Path) -> subprocess.CompletedProcess[str]:
        return subprocess.run(
            [sys.executable, str(VERIFY), "--dir", str(directory)],
            capture_output=True,
            text=True,
            check=False,
        )

    def test_manifest_shape_and_hash(self) -> None:
        completed = self.run_verify(ROOT)
        self.assertEqual(completed.returncode, 0, completed.stderr)
        self.assertIn("bundle ok", completed.stdout)
        manifest = json.loads((ROOT / "manifest.json").read_text())
        self.assertEqual(manifest["schema"], 2)
        self.assertEqual(manifest["id"], "scourge-shot")
        self.assertEqual(manifest["version"], "0.2.1")
        self.assertEqual(manifest["manager_min"], "0.7.0")
        self.assertEqual(manifest["class"], "task")
        self.assertEqual(manifest["scope"], "package")
        self.assertEqual(len(manifest["files"]), 1)
        spec = manifest["files"][0]
        self.assertEqual(
            spec["destination"],
            "/app/share/scourge/packages/scourge-shot/bin/scourge-shot",
        )
        self.assertEqual(spec["mode"], 0o755)
        self.assertEqual(spec["prior"], {"kind": "absent"})
        self.assertEqual(spec["sha256"], manifest["payload"][0]["sha256"])
        self.assertEqual(spec["size"], manifest["payload"][0]["size"])

    def test_upgrade_bundle_prior(self) -> None:
        prior = "a" * 64
        built = subprocess.run(
            ["sh", str(ROOT / "scripts" / "build_bundle.sh"),
             "--prior-sha256", prior],
            cwd=ROOT, capture_output=True, text=True, check=False,
        )
        self.assertEqual(built.returncode, 0, built.stderr)
        manifest = json.loads(
            (ROOT / "out" / "bundle" / "scourge-shot" / "manifest.json").read_text())
        self.assertEqual(
            manifest["files"][0]["prior"],
            {"kind": "sha256", "value": prior},
        )
        fresh = subprocess.run(
            ["sh", str(ROOT / "scripts" / "build_bundle.sh")],
            cwd=ROOT, capture_output=True, text=True, check=False,
        )
        self.assertEqual(fresh.returncode, 0, fresh.stderr)
        manifest = json.loads(
            (ROOT / "out" / "bundle" / "scourge-shot" / "manifest.json").read_text())
        self.assertEqual(manifest["files"][0]["prior"], {"kind": "absent"})

    def test_tampered_payload_is_rejected(self) -> None:
        with tempfile.TemporaryDirectory(prefix="scourge-shot-manifest-") as tmp:
            copy = Path(tmp) / "bundle"
            (copy / "payload").mkdir(parents=True)
            shutil.copy2(ROOT / "manifest.json", copy / "manifest.json")
            shutil.copytree(ROOT / "payload", copy / "payload", dirs_exist_ok=True)
            payload = copy / "payload" / "bin" / "scourge-shot"
            payload.write_bytes(payload.read_bytes() + b"\n# tampered\n")
            completed = self.run_verify(copy)
            self.assertNotEqual(completed.returncode, 0)
            self.assertIn("stale", completed.stderr.lower())


if __name__ == "__main__":
    unittest.main(verbosity=2)
