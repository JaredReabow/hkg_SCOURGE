#!/usr/bin/env python3
# SPDX-FileCopyrightText: 2026 The SCOURGE Project contributors
# SPDX-License-Identifier: AGPL-3.0-only
"""Optional Phase-1B planner smoke test.

Set SCOURGE_PKG_BIN to a Phase-1B-capable scourge-pkg to run. The fixture
deliberately removes the Phase-4 adoption/namespace composite and the two
vendor-unit drop-ins (which need an existing destination for
preserve-and-replace); it proves the remaining schema-2 manifest, payload,
service, UI and file plan is accepted by the real planner.
"""
from __future__ import annotations

import json
import os
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BIN = os.environ.get("SCOURGE_PKG_BIN", "")


@unittest.skipUnless(BIN and Path(BIN).is_file(), "SCOURGE_PKG_BIN not set")
class Phase1BPlanTests(unittest.TestCase):
    def test_core_fresh_plan(self) -> None:
        with tempfile.TemporaryDirectory(prefix="wifi-plan-", dir="/tmp/opencode") as td:
            tmp = Path(td)
            dropbear = tmp / "dropbearmulti"
            dropbear.write_text("test dropbear\n", encoding="utf-8")
            dropbear.chmod(0o755)
            bundle = tmp / "bundle"
            build = subprocess.run(
                ["sh", str(ROOT / "scripts/build_bundle.sh"),
                 "--profile", "fresh", "--dropbear", str(dropbear),
                 "--unsigned", "--out", str(bundle)],
                env=dict(os.environ, SCOURGE_DROPBEAR=str(dropbear)),
                capture_output=True, text=True)
            self.assertEqual(build.returncode, 0, build.stdout + build.stderr)
            manifest_path = bundle / "manifest.json"
            manifest = json.loads(manifest_path.read_text(encoding="utf-8"))
            manifest.pop("adopt", None)
            manifest["relations"].pop("replaces", None)
            manifest["system_changes"] = [
                c for c in manifest["system_changes"]
                if c["kind"] == "home-ui-refresh"]
            drop = {
                "/app/share/scourge/packages/wifi/systemd/60-wifi-foreground.conf",
                "/app/share/scourge/packages/wifi/systemd/60-connman-nodevice.conf",
            }
            manifest["files"] = [f for f in manifest["files"]
                                 if f["destination"] not in drop]
            manifest_path.write_text(json.dumps(manifest, indent=2, sort_keys=True) + "\n",
                                     encoding="utf-8")
            mgr = tmp / "mgr"
            fs = tmp / "fs"
            mgr.mkdir()
            fs.mkdir()
            plan = subprocess.run(
                [BIN, "plan", str(bundle), "--allow-unsigned", "--json"],
                env=dict(os.environ, SCOURGE_ROOT=str(mgr),
                         SCOURGE_FS_ROOT=str(fs), SCOURGE_NO_SYSTEMD="1"),
                capture_output=True, text=True)
            self.assertEqual(plan.returncode, 0, plan.stdout + plan.stderr)
            data = json.loads(plan.stdout)
            self.assertEqual(data["schema"], 2)
            self.assertEqual(data["id"], "wifi")
            self.assertTrue(data["plan_id"].startswith("plan-"))
            self.assertTrue(data["consent_fp"])
            self.assertTrue(data["warnings"])
            self.assertTrue(any(w["severity"] == "hard" for w in data["warnings"]))


if __name__ == "__main__":
    unittest.main()
