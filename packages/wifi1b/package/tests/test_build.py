#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""End-to-end bundle build, hashing, signing and runtime-identity tests."""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
SCRIPTS = ROOT / "scripts"
sys.path.insert(0, str(SCRIPTS))
import validate_manifest  # noqa: E402


class BuildTests(unittest.TestCase):
    def setUp(self) -> None:
        self.tmp = Path(tempfile.mkdtemp(prefix="wifi-build-", dir="/tmp/opencode"))
        self.dropbear = self.tmp / "dropbearmulti"
        self.dropbear.write_text("test dropbearmulti\n", encoding="utf-8")
        self.dropbear.chmod(0o755)
        self.prior = self.tmp / "prior.json"
        self.prior.write_text(json.dumps({
            "WIFI1B_DAEMON": [hashlib.sha256(b"daemon").hexdigest()],
            "WIFI1B_QMLPATCH": [hashlib.sha256(b"patch").hexdigest()],
            "WIFI1B_DROPBEAR": [hashlib.sha256(b"dropbear").hexdigest()],
        }), encoding="utf-8")

    def tearDown(self) -> None:
        shutil.rmtree(self.tmp, ignore_errors=True)

    def build(self, name: str, *args: str, key: Path | None = None,
              key_id: str = "test") -> tuple[subprocess.CompletedProcess, Path]:
        out = self.tmp / name
        env = dict(os.environ, SCOURGE_DROPBEAR=str(self.dropbear))
        command = ["sh", str(SCRIPTS / "build_bundle.sh"),
                   "--out", str(out), "--dropbear", str(self.dropbear), *args]
        if key is not None:
            command += ["--sign-key", str(key), "--key-id", key_id]
        return subprocess.run(command, env=env, capture_output=True, text=True), out

    def test_fresh_unsigned_bundle(self) -> None:
        proc, out = self.build("fresh", "--profile", "fresh", "--unsigned")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(validate_manifest.validate(manifest), [])
        self.assertEqual(manifest["id"], "wifi")
        self.assertEqual(manifest["lineage"], "scourge.wifi")
        self.assertEqual(manifest["services"][0]["unit"], "wifi-daemon.service")
        self.assertEqual(len(manifest["payload"]), len(manifest["files"]))
        for entry in manifest["payload"]:
            path = out / "payload" / entry["path"]
            self.assertEqual(hashlib.sha256(path.read_bytes()).hexdigest(), entry["sha256"])
            self.assertEqual(path.stat().st_size, entry["size"])
        self.assertFalse((out / "manifest.sig").exists())
        build = json.loads((out / "build.json").read_text(encoding="utf-8"))
        self.assertTrue(build["unsigned"])
        self.assertEqual(build["manifest_sha256"],
                         hashlib.sha256((out / "manifest.json").read_bytes()).hexdigest())
        sums = (out / "SHA256SUMS").read_text(encoding="utf-8")
        for line in sums.splitlines():
            digest, name = line.split("  ", 1)
            self.assertEqual(hashlib.sha256((out / name).read_bytes()).hexdigest(), digest)
        identity = subprocess.run([sys.executable, str(SCRIPTS / "check_runtime.py"),
                                   str(out / "payload")], capture_output=True, text=True)
        self.assertEqual(identity.returncode, 0, identity.stderr)

    def test_migrate_prior_any_of(self) -> None:
        proc, out = self.build("migrate", "--profile", "migrate",
                               "--prior-map", str(self.prior), "--unsigned")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
        self.assertEqual(validate_manifest.validate(manifest), [])
        by_dest = {f["destination"]: f for f in manifest["files"]}
        daemon = by_dest["/rw_data/wifi/wifi_daemon"]["prior"]
        self.assertEqual(daemon["kind"], "any_of")
        self.assertEqual(daemon["values"],
                         [hashlib.sha256(b"daemon").hexdigest()])
        connman = by_dest["/etc/systemd/system/connman.service.d/"
                          "60-scourge-nodevice.conf"]["prior"]
        self.assertEqual(connman["kind"], "any_of")
        self.assertNotIn("__", json.dumps(manifest))

    def test_legacy_inventory_build(self) -> None:
        inventory = self.tmp / "captured.tsv"
        subprocess.run([sys.executable, str(SCRIPTS / "generate_inventory.py"),
                        "--prior-map", str(self.prior), "--out", str(inventory),
                        "--strict"], check=True, capture_output=True, text=True)
        proc, out = self.build("inventory", "--profile", "migrate",
                               "--legacy-inventory", str(inventory), "--unsigned")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        manifest = json.loads((out / "manifest.json").read_text(encoding="utf-8"))
        by_dest = {f["destination"]: f for f in manifest["files"]}
        self.assertEqual(by_dest["/rw_data/wifi/wifi_daemon"]["prior"]["kind"],
                         "any_of")
        self.assertTrue((out / "payload/inventory/wifi1b.inventory.tsv").is_file())

    def test_signed_bundle_verifies(self) -> None:
        key = self.tmp / "key.pem"
        subprocess.run(["openssl", "genpkey", "-algorithm", "ED25519",
                        "-out", str(key)], check=True, capture_output=True)
        proc, out = self.build("signed", "--profile", "fresh",
                               key=key, key_id="unit-test")
        self.assertEqual(proc.returncode, 0, proc.stdout + proc.stderr)
        envelope = json.loads((out / "manifest.sig").read_text(encoding="utf-8"))
        self.assertEqual(envelope["alg"], "ed25519")
        self.assertEqual(envelope["key_id"], "unit-test")
        self.assertEqual(len(bytes.fromhex(envelope["signature"])), 64)
        public = self.tmp / "public.pem"
        subprocess.run(["openssl", "pkey", "-in", str(key), "-pubout",
                        "-out", str(public)], check=True, capture_output=True)
        verify = subprocess.run(
            [sys.executable, str(SCRIPTS / "sign_manifest.py"), "verify",
             "--manifest", str(out / "manifest.json"), "--key-id", "unit-test",
             "--pub", str(public), "--sig", str(out / "manifest.sig")],
            capture_output=True, text=True)
        self.assertEqual(verify.returncode, 0, verify.stderr)

    def test_migrate_requires_capture(self) -> None:
        proc, _ = self.build("no-prior", "--profile", "migrate", "--unsigned")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("captured", (proc.stdout + proc.stderr).lower())

    def test_release_requires_signature(self) -> None:
        proc, _ = self.build("unsigned-release", "--profile", "fresh")
        self.assertNotEqual(proc.returncode, 0)
        self.assertIn("sign", (proc.stdout + proc.stderr).lower())

    def test_runtime_identity_gate_catches_legacy(self) -> None:
        payload = self.tmp / "bad-payload"
        payload.mkdir()
        (payload / "leak.txt").write_text("wifi1b\n", encoding="utf-8")
        result = subprocess.run([sys.executable, str(SCRIPTS / "check_runtime.py"),
                                 str(payload)], capture_output=True, text=True)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("leak.txt", result.stderr)


if __name__ == "__main__":
    unittest.main()
